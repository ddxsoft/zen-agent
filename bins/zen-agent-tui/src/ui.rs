use anyhow::Result;
use crossterm::{
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::{CrosstermBackend, TestBackend},
    layout::{Constraint, Layout},
    prelude::Frame,
    widgets::{Block, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap},
    Terminal,
};
use std::io::{stdout, Stdout};
use unicode_width::UnicodeWidthChar;

use crate::client::{
    AggregatedDiagnosticsSnapshot, ApprovalRequestSnapshot, AutonomyAuditEventSnapshot,
    ChannelBindingDecisionSnapshot, ChannelBindingsSnapshot, ChannelDeliveryAttemptSnapshot,
    ChannelDeliveryWorkerStatusSnapshot, ChannelIngressDiagnosticSnapshot,
    ChannelPromptEvidenceSnapshot, ChannelSnapshot, ChannelTransportPilotSnapshot,
    ChatWorkflowSnapshot, ControlPlaneStatusSnapshot, DelegationScopeSnapshot,
    DependencyPreparationProposalSnapshot, DependencyPreparationRunResult,
    DependencyPreparationSnapshot, DraftFollowUpResumeSnapshot, ExternalSourceTrustPolicySnapshot,
    FeishuCheckSnapshot, FollowUpTaskSnapshot, LearningIntentSnapshot,
    ManagedRuntimeStatusSnapshot, McpAuthorizationSnapshot, MemoryEvidenceSnapshot,
    MemoryRecallCitationSnapshot, ProfileFactSnapshot, ProviderProfileSnapshot,
    ProviderStatusSnapshot, RuntimeCacheCleanupEvidenceSnapshot, RuntimeCacheEntrySnapshot,
    RuntimeCachePruneProposalSnapshot, RuntimeEventSnapshot, RuntimeSourcePolicySnapshot,
    ScheduleIntentSnapshot, ScheduleRunPreviewSnapshot, ScheduledAutomationRunSnapshot,
    ScheduledAutomationTickResult, SessionDiagnosticsSnapshot, SessionSnapshot,
    SessionTranscriptSnapshot, SkillCandidateSnapshot, SkillRegistryEntrySnapshot,
    StewardshipGoalSnapshot, TaskDiagnosticsSnapshot, TaskGraphDiagnosticsSnapshot, TaskSnapshot,
    WatchTriggerSnapshot,
};
use crate::composer::ComposerState;
use zen_agent_presentation::{
    classify_runtime_event_for_safe_line, project_chat_event, ChatEventInput, ChatEventPayload,
    ProjectionSession,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TranscriptScrollPosition {
    #[default]
    FollowBottom,
    Offset(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ChatStatusPriority {
    #[default]
    GenericActivity,
    ToolActivity,
    Retry,
    RebuildOrFallback,
    Approval,
    Terminal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractiveChatState {
    pub session_id: String,
    pub composer: ComposerState,
    pub active_skills: crate::client::ActiveSkillSet,
    pub skill_status_line: String,
    pub skill_warning_line: Option<String>,
    pub transcript_lines: Vec<String>,
    pub transcript_scroll_position: TranscriptScrollPosition,
    pub assistant_stream_text: String,
    pub latest_task_id: Option<String>,
    pub latest_task_state: Option<String>,
    pub latest_approval_request_id: Option<String>,
    pub latest_approval_state: Option<String>,
    pub latest_approval_target: Option<String>,
    pub latest_approval_workspace_root: Option<String>,
    pub latest_approval_sandbox_profile: Option<String>,
    pub latest_approval_risk_reason: Option<String>,
    pub latest_approval_remembered_state: Option<String>,
    pub latest_approval_estimated_tool_units: u32,
    pub latest_tool_activity: Vec<String>,
    pub latest_context_signal: Option<String>,
    pub latest_memory_signal: Option<String>,
    pub latest_recovery_signal: Option<String>,
    pub consumed_tool_units: u32,
    pub max_tool_units: u32,
    pub latest_sequence_no: u64,
    pub status_line: String,
    status_priority: ChatStatusPriority,
    status_sticky_until_submit: bool,
    pub runtime_events: Vec<RuntimeEventSnapshot>,
}

impl InteractiveChatState {
    pub fn for_session(session_id: String) -> Self {
        Self::for_session_with_skills(session_id, Vec::<String>::new())
    }

    pub fn for_session_with_skills(session_id: String, skill_names: Vec<String>) -> Self {
        let active_skills = crate::client::ActiveSkillSet::from_names(skill_names);
        let skill_status_line = crate::client::format_skill_status(active_skills.as_slice());
        Self {
            session_id,
            composer: ComposerState::new(),
            active_skills,
            skill_status_line,
            skill_warning_line: None,
            transcript_lines: Vec::new(),
            transcript_scroll_position: TranscriptScrollPosition::FollowBottom,
            assistant_stream_text: String::new(),
            latest_task_id: None,
            latest_task_state: None,
            latest_approval_request_id: None,
            latest_approval_state: None,
            latest_approval_target: None,
            latest_approval_workspace_root: None,
            latest_approval_sandbox_profile: None,
            latest_approval_risk_reason: None,
            latest_approval_remembered_state: None,
            latest_approval_estimated_tool_units: 0,
            latest_tool_activity: Vec::new(),
            latest_context_signal: None,
            latest_memory_signal: None,
            latest_recovery_signal: None,
            consumed_tool_units: 0,
            max_tool_units: 0,
            latest_sequence_no: 0,
            status_line: String::new(),
            status_priority: ChatStatusPriority::GenericActivity,
            status_sticky_until_submit: false,
            runtime_events: Vec::new(),
        }
    }

    pub fn refresh_skill_status(&mut self) {
        self.skill_status_line = crate::client::format_skill_status(self.active_skills.as_slice());
    }

    pub fn begin_user_submit(&mut self) {
        self.status_line = "正在提交请求…".to_owned();
        self.status_priority = ChatStatusPriority::GenericActivity;
        self.status_sticky_until_submit = false;
    }

    fn apply_status_if_higher(
        &mut self,
        text: impl Into<String>,
        priority: ChatStatusPriority,
        sticky_until_submit: bool,
    ) {
        if self.status_sticky_until_submit && priority < ChatStatusPriority::Terminal {
            return;
        }
        if self.status_line.is_empty() || priority >= self.status_priority {
            self.status_line = text.into();
            self.status_priority = priority;
            self.status_sticky_until_submit = sticky_until_submit;
        }
    }

    fn push_semantic_activity(&mut self, line: impl Into<String>) {
        const MAX_ACTIVITY_LINES: usize = 16;
        self.latest_tool_activity.push(line.into());
        if self.latest_tool_activity.len() > MAX_ACTIVITY_LINES {
            let overflow = self.latest_tool_activity.len() - MAX_ACTIVITY_LINES;
            self.latest_tool_activity.drain(..overflow);
        }
    }

    fn is_handled_interactive_runtime_event(event_type: &str) -> bool {
        matches!(
            event_type,
            "UserPromptSubmitted"
                | "AssistantTurnCompleted"
                | "TaskStateChanged"
                | "ApprovalRequired"
                | "SessionInterrupted"
                | "SessionResumed"
                | "ApprovalResolved"
                | "ToolCallCompleted"
                | "ToolCallRequested"
                | "ToolCallStarted"
                | "ModelRetryScheduled"
                | "ProviderClientRebuilt"
                | "ModelFallbackSelected"
                | "AssistantTurnInterrupted"
                | "AssistantTurnFailed"
                | "TurnCancelled"
                | "ContextSignalEmitted"
        )
    }

    fn push_safe_chat_activity_from_input(&mut self, input: &ChatEventInput) {
        let mut session = ProjectionSession::new("tui:chat-safe");
        let document = project_chat_event(input, &mut session);
        if let Ok(activity) = crate::presentation::chat_event_activity(&document) {
            if !activity.is_empty() {
                self.push_semantic_activity(activity);
            }
        }
    }

    fn push_safe_chat_activity(&mut self, event: &RuntimeEventSnapshot) {
        let Some(input) = classify_runtime_event_for_safe_line(event) else {
            return;
        };
        self.push_safe_chat_activity_from_input(&input);
    }

    pub fn apply_runtime_event(&mut self, event: &RuntimeEventSnapshot) {
        self.latest_sequence_no = event.latest_sequence_no.max(event.sequence_no);
        self.runtime_events.push(event.clone());

        if let Some(input) = classify_runtime_event_for_safe_line(event) {
            match &input.payload {
                ChatEventPayload::AssistantDelta {
                    accumulated_text, ..
                } => {
                    self.assistant_stream_text.push_str(accumulated_text);
                    return;
                }
                ChatEventPayload::Malformed { .. } | ChatEventPayload::MissingField { .. } => {
                    self.push_safe_chat_activity_from_input(&input);
                    return;
                }
                ChatEventPayload::Unknown { .. }
                    if !Self::is_handled_interactive_runtime_event(&event.event_type) =>
                {
                    self.push_safe_chat_activity_from_input(&input);
                    return;
                }
                _ => {}
            }
        }

        let parsed = serde_json::from_str::<serde_json::Value>(&event.payload_json);
        let Ok(value) = parsed else {
            if event.event_type == "AssistantDelta"
                || !Self::is_handled_interactive_runtime_event(&event.event_type)
            {
                self.push_safe_chat_activity(event);
            } else {
                self.apply_status_if_higher(
                    format!("event payload parse degraded: {}", event.event_type),
                    ChatStatusPriority::GenericActivity,
                    false,
                );
            }
            return;
        };

        match event.event_type.as_str() {
            "UserPromptSubmitted" => {
                self.begin_user_submit();
                if let Some(prompt_text) = value.get("prompt_text").and_then(|text| text.as_str()) {
                    let line = format!("user: {prompt_text}");
                    if !self
                        .transcript_lines
                        .iter()
                        .any(|existing| existing == &line)
                    {
                        self.transcript_lines.push(line);
                    }
                }
            }
            "AssistantTurnCompleted" => {
                clear_pending_approval_lines(&mut self.transcript_lines);
                if let Some(assistant_text) =
                    value.get("assistant_text").and_then(|text| text.as_str())
                {
                    let line = format!("assistant: {assistant_text}");
                    if !self
                        .transcript_lines
                        .iter()
                        .any(|existing| existing == &line)
                    {
                        self.transcript_lines.push(line);
                    }
                    self.assistant_stream_text.clear();
                    self.apply_status_if_higher("模型调用完成", ChatStatusPriority::Terminal, true);
                } else {
                    self.apply_status_if_higher(
                        format!("event payload parse degraded: {}", event.event_type),
                        ChatStatusPriority::GenericActivity,
                        false,
                    );
                }
            }
            "TaskStateChanged" => {
                self.latest_task_id = value
                    .get("task_id")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
                self.latest_task_state = value
                    .get("to_state")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
            }
            "ApprovalRequired" => {
                self.latest_task_id = value
                    .get("task_id")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
                self.latest_task_state = Some("WAITING_APPROVAL".to_owned());
                self.latest_approval_request_id = value
                    .get("approval_request_id")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
                self.latest_approval_state = Some("PENDING".to_owned());
                self.latest_approval_target = value
                    .get("command")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned)
                    .or_else(|| {
                        value
                            .get("path")
                            .and_then(|text| text.as_str())
                            .map(str::to_owned)
                    })
                    .or_else(|| {
                        value
                            .get("requested_action")
                            .and_then(|text| text.as_str())
                            .map(str::to_owned)
                    });
                self.latest_approval_workspace_root = value
                    .get("workspace_root")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
                self.latest_approval_sandbox_profile = value
                    .get("sandbox_profile_name")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
                self.latest_approval_risk_reason = value
                    .get("risk_reason")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
                self.latest_approval_estimated_tool_units = value
                    .get("estimated_tool_units")
                    .and_then(|item| item.as_u64())
                    .unwrap_or(0)
                    as u32;
                let pending_line = format!(
                    "assistant(pending approval): {}",
                    describe_pending_approval(&value)
                );
                if !self
                    .transcript_lines
                    .iter()
                    .any(|existing| existing == &pending_line)
                {
                    self.transcript_lines.push(pending_line);
                }
                self.apply_status_if_higher("等待操作批准", ChatStatusPriority::Approval, false);
            }
            "SessionInterrupted" => {
                let reason = value
                    .get("reason")
                    .and_then(|text| text.as_str())
                    .unwrap_or("operator request");
                self.apply_status_if_higher(
                    format!("session interrupted: {reason}"),
                    ChatStatusPriority::Terminal,
                    true,
                );
            }
            "SessionResumed" => {
                let resumed_from = value
                    .get("resumed_from")
                    .and_then(|text| text.as_str())
                    .unwrap_or("INTERRUPTED");
                self.apply_status_if_higher(
                    format!("session resumed from {resumed_from}"),
                    ChatStatusPriority::Terminal,
                    true,
                );
            }
            "ApprovalResolved" => {
                clear_pending_approval_lines(&mut self.transcript_lines);
                self.latest_approval_request_id = value
                    .get("approval_request_id")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
                self.latest_approval_state = value
                    .get("decision")
                    .and_then(|text| text.as_str())
                    .map(str::to_owned);
                if !self.status_sticky_until_submit {
                    self.status_line = "批准已处理，继续执行".to_owned();
                    self.status_priority = ChatStatusPriority::GenericActivity;
                }
            }
            "ToolCallCompleted" => {
                let mut projection_session =
                    zen_agent_presentation::ProjectionSession::new("tui:tool-completed");
                let document = zen_agent_presentation::project_tool_event(
                    event.event_type.as_str(),
                    &value,
                    &mut projection_session,
                );
                if document.warnings.is_empty() {
                    let tool_name = crate::presentation::tool_call_name(&document)
                        .expect("tool event projector must emit a tool call block");
                    let contract = crate::tool_result_legacy::contract_kind_from_event(&value);
                    self.push_semantic_activity(
                        crate::presentation::tool_event_activity(
                            event.event_type.as_str(),
                            &document,
                            &contract,
                        )
                        .expect("tool event projector must emit a tool call block"),
                    );
                    self.apply_status_if_higher(
                        format!("工具执行完成：{tool_name}"),
                        ChatStatusPriority::ToolActivity,
                        false,
                    );
                } else {
                    self.apply_status_if_higher(
                        format!("event payload parse degraded: {}", event.event_type),
                        ChatStatusPriority::GenericActivity,
                        false,
                    );
                }
            }
            "ToolCallRequested" | "ToolCallStarted" => {
                let mut projection_session =
                    zen_agent_presentation::ProjectionSession::new("tui:tool-active");
                let document = zen_agent_presentation::project_tool_event(
                    event.event_type.as_str(),
                    &value,
                    &mut projection_session,
                );
                if document.warnings.is_empty() {
                    let tool_name = crate::presentation::tool_call_name(&document)
                        .expect("tool event projector must emit a tool call block");
                    self.push_semantic_activity(
                        crate::presentation::tool_event_activity(
                            event.event_type.as_str(),
                            &document,
                            "",
                        )
                        .expect("tool event projector must emit a tool call block"),
                    );
                    self.apply_status_if_higher(
                        format!("正在执行工具：{tool_name}"),
                        ChatStatusPriority::ToolActivity,
                        false,
                    );
                } else {
                    self.apply_status_if_higher(
                        format!("event payload parse degraded: {}", event.event_type),
                        ChatStatusPriority::GenericActivity,
                        false,
                    );
                }
            }
            "ModelRetryScheduled" => {
                let attempt = value
                    .get("next_attempt_no")
                    .and_then(|item| item.as_u64())
                    .unwrap_or(0);
                let remaining = value
                    .get("remaining_total_attempts")
                    .and_then(|item| item.as_u64())
                    .unwrap_or(0);
                let total = if remaining == 0 {
                    attempt
                } else {
                    attempt.saturating_add(remaining).saturating_sub(1)
                };
                let delay_ms = value
                    .get("delay_ms")
                    .and_then(|item| item.as_u64())
                    .unwrap_or(0);
                let delay_seconds = delay_ms as f64 / 1_000.0;
                self.push_semantic_activity(format!(
                    "模型恢复：第 {attempt}/{total} 次尝试将在 {delay_ms}ms 后开始"
                ));
                self.apply_status_if_higher(
                    format!("模型暂时不可用，{delay_seconds:.1} 秒后重试（{attempt}/{total}）"),
                    ChatStatusPriority::Retry,
                    false,
                );
            }
            "ProviderClientRebuilt" => {
                let generation = value
                    .get("new_generation")
                    .and_then(|item| item.as_u64())
                    .unwrap_or(0);
                self.push_semantic_activity(format!("模型连接已重建（代次 {generation}）"));
                self.apply_status_if_higher(
                    "模型连接已重建，正在重试",
                    ChatStatusPriority::RebuildOrFallback,
                    false,
                );
            }
            "ModelFallbackSelected" => {
                self.push_semantic_activity("已选择备用模型线路");
                self.apply_status_if_higher(
                    "已切换备用模型，正在重试",
                    ChatStatusPriority::RebuildOrFallback,
                    false,
                );
            }
            "AssistantTurnInterrupted" => {
                let partial_output_preserved = value
                    .get("partial_output_preserved")
                    .and_then(|item| item.as_bool())
                    .unwrap_or(false);
                if partial_output_preserved {
                    if let Some(partial_text) =
                        value.get("partial_text").and_then(|item| item.as_str())
                    {
                        let line = format!("assistant(partial): {partial_text}");
                        if !partial_text.is_empty()
                            && !self.transcript_lines.iter().any(|item| item == &line)
                        {
                            self.transcript_lines.push(line);
                        }
                    }
                }
                let suffix = if partial_output_preserved {
                    "（已保留部分输出）"
                } else {
                    ""
                };
                self.push_semantic_activity("模型调用已中断");
                self.apply_status_if_higher(
                    format!("模型调用已中断{suffix}"),
                    ChatStatusPriority::Terminal,
                    true,
                );
            }
            "AssistantTurnFailed" => {
                let category = value
                    .get("category")
                    .and_then(|item| item.as_str())
                    .unwrap_or("");
                let display_message = safe_model_failure_message(category);
                self.push_semantic_activity(format!("模型调用失败：{display_message}"));
                self.apply_status_if_higher(
                    format!("模型调用失败：{display_message}"),
                    ChatStatusPriority::Terminal,
                    true,
                );
            }
            "TurnCancelled" => {
                self.push_semantic_activity("模型调用已取消");
                self.apply_status_if_higher("模型调用已取消", ChatStatusPriority::Terminal, true);
            }
            "ContextSignalEmitted" => {
                let pressure = value
                    .get("pressure_state")
                    .and_then(|text| text.as_str())
                    .unwrap_or("");
                let used = value
                    .get("used_context_units")
                    .and_then(|item| item.as_u64())
                    .unwrap_or(0);
                let max = value
                    .get("max_context_units")
                    .and_then(|item| item.as_u64())
                    .unwrap_or(0);
                let note = value
                    .get("note")
                    .and_then(|text| text.as_str())
                    .unwrap_or("");
                self.latest_context_signal = if pressure.is_empty() {
                    None
                } else if used > 0 && max > 0 {
                    Some(format!("{pressure} {used}/{max}"))
                } else {
                    Some(pressure.to_owned())
                };
                self.latest_memory_signal = parse_memory_signal(note);
                self.latest_recovery_signal = parse_recovery_signal(note);
            }
            _ => {
                self.push_safe_chat_activity(event);
            }
        }
    }

    pub fn apply_chat_snapshot(&mut self, snapshot: &ChatWorkflowSnapshot) {
        let same_session = self.session_id == snapshot.session.session_id;
        let existing_transcript_lines = if same_session {
            self.transcript_lines.clone()
        } else {
            Vec::new()
        };
        let existing_assistant_stream_text = if same_session {
            self.assistant_stream_text.clone()
        } else {
            String::new()
        };
        self.session_id = snapshot.session.session_id.clone();
        self.transcript_lines = snapshot
            .transcript
            .items
            .iter()
            .map(|item| format!("{}: {}", item.role, item.text))
            .collect();
        self.latest_task_id = snapshot
            .latest_task
            .as_ref()
            .map(|task| task.task_id.clone());
        self.latest_task_state = snapshot
            .latest_task
            .as_ref()
            .map(|task| task.lifecycle_state.clone());
        self.latest_approval_request_id = snapshot
            .latest_approval
            .as_ref()
            .map(|approval| approval.approval_request_id.clone());
        self.latest_approval_state = snapshot
            .latest_approval
            .as_ref()
            .map(|approval| approval.approval_state.clone());
        self.latest_approval_target = snapshot.latest_approval.as_ref().map(approval_target);
        self.latest_approval_workspace_root = snapshot
            .latest_approval
            .as_ref()
            .and_then(|approval| approval.workspace_root.clone());
        self.latest_approval_sandbox_profile =
            snapshot.latest_approval.as_ref().and_then(|approval| {
                if approval.sandbox_profile_name.is_empty() {
                    None
                } else {
                    Some(approval.sandbox_profile_name.clone())
                }
            });
        self.latest_approval_risk_reason = snapshot.latest_approval.as_ref().and_then(|approval| {
            if approval.risk_reason.is_empty() {
                None
            } else {
                Some(approval.risk_reason.clone())
            }
        });
        self.latest_approval_remembered_state =
            snapshot.latest_approval.as_ref().and_then(|approval| {
                if approval.remembered_decision_state.is_empty() {
                    None
                } else {
                    Some(approval.remembered_decision_state.clone())
                }
            });
        self.latest_approval_estimated_tool_units = snapshot
            .latest_approval
            .as_ref()
            .map(|approval| approval.estimated_tool_units)
            .unwrap_or(0);
        self.consumed_tool_units = snapshot.budget_usage.consumed_tool_units;
        self.max_tool_units = snapshot.budget_usage.max_tool_units;
        self.latest_context_signal = match (
            snapshot.latest_context_pressure_state.as_deref(),
            snapshot.latest_context_used_units,
            snapshot.latest_context_max_units,
        ) {
            (Some(state), Some(used), Some(max)) => Some(format!("{state} {used}/{max}")),
            (Some(state), _, _) => Some(state.to_owned()),
            _ => None,
        };
        let memory_signal = format_memory_signal(
            snapshot.memory_recall_state.as_deref(),
            snapshot.memory_recall_count,
            snapshot.memory_write_state.as_deref(),
            snapshot.latest_memory_recall_summary.as_deref(),
            &snapshot.memory_recall_citations,
        );
        self.latest_memory_signal = (!memory_signal.is_empty()).then_some(memory_signal);
        self.latest_recovery_signal = match (
            snapshot.recovery_projection_state.as_deref(),
            snapshot.latest_compression_summary.as_deref(),
        ) {
            (Some(recovery), Some(compression)) => Some(format!("{recovery} {compression}")),
            (Some(recovery), None) => Some(recovery.to_owned()),
            _ => None,
        };
        self.assistant_stream_text.clear();
        self.runtime_events.clear();
        for event in &snapshot.runtime_events {
            self.apply_runtime_event(event);
        }

        for line in existing_transcript_lines {
            if line.starts_with("assistant(pending approval): ")
                && !self
                    .latest_approval_state
                    .as_deref()
                    .is_some_and(|state| state == "PENDING")
            {
                continue;
            }
            if !self
                .transcript_lines
                .iter()
                .any(|existing| existing == &line)
            {
                self.transcript_lines.push(line);
            }
        }

        let snapshot_completed_assistant_turn = snapshot
            .runtime_events
            .iter()
            .any(|event| event.event_type == "AssistantTurnCompleted")
            || snapshot.session.last_event_type == "AssistantTurnCompleted";
        if self.assistant_stream_text.is_empty()
            && !existing_assistant_stream_text.is_empty()
            && !snapshot_completed_assistant_turn
        {
            self.assistant_stream_text = existing_assistant_stream_text;
        }
    }

    pub fn scroll_transcript_up(&mut self, lines: u16, max_scroll: u16) {
        let current = self.current_transcript_scroll(max_scroll);
        self.transcript_scroll_position =
            TranscriptScrollPosition::Offset(current.saturating_sub(lines));
    }

    pub fn scroll_transcript_down(&mut self, lines: u16, max_scroll: u16) {
        let current = self.current_transcript_scroll(max_scroll);
        let next = current.saturating_add(lines).min(max_scroll);
        self.transcript_scroll_position = if next >= max_scroll {
            TranscriptScrollPosition::FollowBottom
        } else {
            TranscriptScrollPosition::Offset(next)
        };
    }

    pub fn scroll_transcript_top(&mut self) {
        self.transcript_scroll_position = TranscriptScrollPosition::Offset(0);
    }

    pub fn scroll_transcript_bottom(&mut self) {
        self.transcript_scroll_position = TranscriptScrollPosition::FollowBottom;
    }

    pub fn current_transcript_scroll(&self, max_scroll: u16) -> u16 {
        match self.transcript_scroll_position {
            TranscriptScrollPosition::FollowBottom => max_scroll,
            TranscriptScrollPosition::Offset(offset) => offset.min(max_scroll),
        }
    }
}

pub fn draw_status_dashboard(frame: &mut Frame, snapshot: &ControlPlaneStatusSnapshot) {
    draw_status_dashboard_with_catalog(frame, snapshot, None);
}

pub fn draw_status_dashboard_with_catalog(
    frame: &mut Frame,
    snapshot: &ControlPlaneStatusSnapshot,
    skill_catalog: Option<&crate::client::SkillCatalogProjectionSnapshot>,
) {
    let mut projection_session =
        zen_agent_presentation::ProjectionSession::new("tui:status-dashboard");
    let document =
        zen_agent_presentation::project_control_plane_status(snapshot, &mut projection_session);
    let sections = crate::presentation::status_dashboard_sections(&document)
        .expect("status projector must emit a status block");
    let skill_catalog_lines = render_skill_catalog_summary_lines(skill_catalog, None).join("\n");

    let areas = Layout::vertical([
        Constraint::Length(4),
        Constraint::Length(3),
        Constraint::Length(7),
        Constraint::Length(6),
        Constraint::Min(3),
    ])
    .split(frame.area());

    frame.render_widget(
        Paragraph::new(sections.connection)
            .block(Block::default().title("Connection").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(sections.version)
            .block(Block::default().title("Version").borders(Borders::ALL)),
        areas[1],
    );

    frame.render_widget(
        Paragraph::new(skill_catalog_lines).block(
            Block::default()
                .title("Unified Skills")
                .borders(Borders::ALL),
        ),
        areas[2],
    );

    frame.render_widget(
        Paragraph::new(sections.registry).block(
            Block::default()
                .title("Remote Registry")
                .borders(Borders::ALL),
        ),
        areas[3],
    );

    frame.render_widget(
        Paragraph::new(sections.session_shell).block(
            Block::default()
                .title("Session Shell")
                .borders(Borders::ALL),
        ),
        areas[4],
    );
}

pub fn render_skill_catalog_summary_lines(
    catalog: Option<&crate::client::SkillCatalogProjectionSnapshot>,
    catalog_error: Option<&(String, std::time::Instant)>,
) -> Vec<String> {
    let mut lines = vec!["Unified Skills".to_owned()];
    let Some(catalog) = catalog else {
        if let Some((message, time)) = catalog_error {
            lines.push(format!(
                "skill catalog error ({}s ago): {}",
                time.elapsed().as_secs(),
                message
            ));
        } else {
            lines.push("skill catalog has not been loaded".to_owned());
        }
        return lines;
    };

    lines.push(format!("catalog_generated_at: {}", catalog.generated_at));
    lines.push(format!("catalog_workspace: {}", catalog.scope.workspace_id));

    if catalog.entries.is_empty() {
        lines.push("no skills reported by unified catalog".to_owned());
        return lines;
    }

    for entry in catalog.entries.iter().take(8) {
        let primary_reason = entry
            .reason_codes
            .first()
            .map(|reason| reason.as_str())
            .unwrap_or("none");
        lines.push(format!(
            "{} availability={} reason={} source={}/{}",
            entry.identity.stable_name,
            entry.availability.as_str(),
            primary_reason,
            entry.identity.source_kind.as_str(),
            entry.identity.root_label
        ));
    }
    if catalog.entries.len() > 8 {
        lines.push(format!("... {} more skills", catalog.entries.len() - 8));
    }
    lines
}
pub fn render_status_to_terminal(snapshot: &ControlPlaneStatusSnapshot) -> Result<()> {
    render_status_to_terminal_with_catalog(snapshot, None)
}

pub fn render_status_to_terminal_with_catalog(
    snapshot: &ControlPlaneStatusSnapshot,
    skill_catalog: Option<&crate::client::SkillCatalogProjectionSnapshot>,
) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_status_dashboard_with_catalog(frame, snapshot, skill_catalog))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_status_to_string(
    snapshot: &ControlPlaneStatusSnapshot,
    width: u16,
    height: u16,
) -> String {
    render_status_to_string_with_catalog(snapshot, None, width, height)
}

pub fn render_status_to_string_with_catalog(
    snapshot: &ControlPlaneStatusSnapshot,
    skill_catalog: Option<&crate::client::SkillCatalogProjectionSnapshot>,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_status_dashboard_with_catalog(frame, snapshot, skill_catalog))
        .expect("draw status panel");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_task_board(frame: &mut Frame, tasks: &[TaskSnapshot]) {
    let mut projection_session = zen_agent_presentation::ProjectionSession::new("tui:task-board");
    let document = zen_agent_presentation::project_tasks(tasks, &mut projection_session);
    let body = crate::presentation::task_board_body(&document)
        .expect("task projector must emit task blocks");

    frame.render_widget(
        Paragraph::new(body).block(Block::default().title("Tasks").borders(Borders::ALL)),
        frame.area(),
    );
}

pub fn render_task_board_to_terminal(tasks: &[TaskSnapshot]) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_task_board(frame, tasks))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_task_board_to_string(tasks: &[TaskSnapshot], width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_task_board(frame, tasks))
        .expect("draw task board");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn format_task_graph_summary_lines(snapshot: &TaskGraphDiagnosticsSnapshot) -> String {
    let children = snapshot
        .children
        .iter()
        .map(|child| {
            format!(
                "{} | {} | {} | {} | {} | {}",
                child.task_id,
                child.lifecycle_state,
                child.progress_state,
                child.relationship_kind,
                child.propagation_policy,
                child.operator_reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        concat!(
            "root={} inspected={} parent={}\n",
            "depth={} children={} running={} completed={} failed={} canceled={} waiting_approval={}\n",
            "progress={} propagation={} resume={} latest_failure={} latest_approval={}\n",
            "redaction={}\n",
            "{}"
        ),
        snapshot.root_task_id,
        snapshot.inspected_task_id,
        snapshot.parent_task_id.as_deref().unwrap_or(""),
        snapshot.graph_depth,
        snapshot.child_count,
        snapshot.running_child_count,
        snapshot.completed_child_count,
        snapshot.failed_child_count,
        snapshot.canceled_child_count,
        snapshot.waiting_approval_child_count,
        snapshot.progress_state,
        snapshot.parent_propagation_state,
        snapshot.resume_readiness,
        snapshot.latest_child_failure.as_deref().unwrap_or(""),
        snapshot.latest_child_approval.as_deref().unwrap_or(""),
        snapshot.redaction_marker,
        children
    )
}

pub fn draw_task_graph_diagnostics(frame: &mut Frame, snapshot: &TaskGraphDiagnosticsSnapshot) {
    frame.render_widget(
        Paragraph::new(format_task_graph_summary_lines(snapshot))
            .block(Block::default().title("Task Graph").borders(Borders::ALL))
            .wrap(Wrap { trim: false }),
        frame.area(),
    );
}

pub fn render_task_graph_diagnostics_for_test(
    snapshot: &TaskGraphDiagnosticsSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_task_graph_diagnostics(frame, snapshot))
        .expect("draw task graph diagnostics");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_profile_dashboard(frame: &mut Frame, facts: &[ProfileFactSnapshot]) {
    let body = facts
        .iter()
        .map(|fact| {
            format!(
                "{} | {} | {} | confidence={} | evidence={}",
                fact.profile_key,
                fact.kind,
                fact.state,
                fact.confidence,
                fact.stable_evidence_count
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    frame.render_widget(
        Paragraph::new(body).block(Block::default().title("Profile").borders(Borders::ALL)),
        frame.area(),
    );
}

pub fn render_profile_dashboard_to_string(
    facts: &[ProfileFactSnapshot],
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_profile_dashboard(frame, facts))
        .expect("draw profile dashboard");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_skill_candidate_queue(frame: &mut Frame, candidates: &[SkillCandidateSnapshot]) {
    let body = if candidates.is_empty() {
        "Skill candidates: none".to_owned()
    } else {
        candidates
            .iter()
            .map(|candidate| {
                format!(
                    "{} | {} | {} | confidence={} | {}",
                    candidate.state,
                    candidate.risk_label,
                    candidate.skill_candidate_id,
                    candidate.confidence,
                    candidate.title
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    frame.render_widget(
        Paragraph::new(body).block(
            Block::default()
                .title("Skill candidates")
                .borders(Borders::ALL),
        ),
        frame.area(),
    );
}

pub fn render_skill_candidate_queue_to_string(
    candidates: &[SkillCandidateSnapshot],
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_skill_candidate_queue(frame, candidates))
        .expect("draw skill candidate queue");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_learning_intents(frame: &mut Frame, intents: &[LearningIntentSnapshot]) {
    let pending_count = intents
        .iter()
        .filter(|intent| intent.review_state == "PENDING_REVIEW")
        .count();
    let body = if intents.is_empty() {
        "pending=0\nLearning intents: none".to_owned()
    } else {
        let rows = intents
            .iter()
            .map(|intent| {
                let route = intent
                    .route_result
                    .as_ref()
                    .map(|route| format!(" route={} {}", route.target, route.status))
                    .unwrap_or_default();
                format!(
                    "{} | {} | {} | confidence={} | task={} | goal={} | {}{}",
                    intent.review_state,
                    intent.risk_label,
                    intent.kind,
                    intent.confidence,
                    intent.source_task_id,
                    intent.source_goal_id,
                    intent.proposed_content,
                    route
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!("pending={pending_count}\n{rows}")
    };

    frame.render_widget(
        Paragraph::new(body).block(
            Block::default()
                .title("Learning intents")
                .borders(Borders::ALL),
        ),
        frame.area(),
    );
}

pub fn render_learning_intents_to_string(
    intents: &[LearningIntentSnapshot],
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_learning_intents(frame, intents))
        .expect("draw learning intents");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_schedule_intents(frame: &mut Frame, intents: &[ScheduleIntentSnapshot]) {
    let pending_count = intents
        .iter()
        .filter(|intent| intent.review_state == "PENDING_REVIEW")
        .count();
    let body = if intents.is_empty() {
        "pending=0\nSchedule intents: none".to_owned()
    } else {
        let rows = intents
            .iter()
            .map(|intent| {
                format!(
                    "{} | review={} | {} | next_due={} | autonomy={} | watch_trigger_created={}",
                    intent.state,
                    intent.review_state,
                    intent.recurrence_summary,
                    intent.next_due_at,
                    intent.required_autonomy_level,
                    intent.watch_trigger_created
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!("pending={pending_count}\n{rows}")
    };
    frame.render_widget(
        Paragraph::new(body).block(
            Block::default()
                .title("Schedule intents")
                .borders(Borders::ALL),
        ),
        frame.area(),
    );
}

pub fn render_schedule_intents_to_string(
    intents: &[ScheduleIntentSnapshot],
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| draw_schedule_intents(frame, intents))
        .expect("draw schedule intents");
    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_schedule_preview_queue_to_string(
    previews: &[ScheduleRunPreviewSnapshot],
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| {
            let ready_count = previews
                .iter()
                .filter(|preview| preview.reason_code == "schedule.preview.ready")
                .count();
            let body = if previews.is_empty() {
                "ready=0\nSchedule previews: none".to_owned()
            } else {
                let rows = previews
                    .iter()
                    .map(format_schedule_preview_queue_row)
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("ready={ready_count} total={}\n{rows}", previews.len())
            };
            frame.render_widget(
                Paragraph::new(body)
                    .block(
                        Block::default()
                            .title("Schedule Preview Queue")
                            .borders(Borders::ALL),
                    )
                    .wrap(Wrap { trim: true }),
                frame.area(),
            );
        })
        .expect("draw schedule preview queue");
    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

fn format_schedule_preview_queue_row(preview: &ScheduleRunPreviewSnapshot) -> String {
    format!(
        concat!(
            "{} goal={} trigger={} next={}\n",
            "gate={} gate_reason={} missed_run_policy: {} retry_policy: {}\n",
            "retry_posture={} blocked={} degraded={} reason={}\n",
            "side_effects: {} redaction_marker: {} upcoming={}"
        ),
        preview.schedule_intent_id,
        preview.goal_id,
        if preview.watch_trigger_id.is_empty() {
            "none"
        } else {
            preview.watch_trigger_id.as_str()
        },
        preview.next_due_at,
        preview.scheduler_gate_policy,
        non_empty_value(&preview.scheduler_gate_reason, "none"),
        preview.missed_run_policy,
        preview.retry_policy,
        preview.retry_posture,
        non_empty_value(&preview.blocked_reason, "none"),
        non_empty_value(&preview.degraded_reason, "none"),
        preview.reason_code,
        preview.side_effects,
        preview.redaction_marker,
        preview.upcoming_due_at.join(",")
    )
}

pub fn render_scheduled_automation_run_diagnostics_for_test(
    runs: &[ScheduledAutomationRunSnapshot],
    tick: Option<&ScheduledAutomationTickResult>,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| {
            let count_line = tick
                .map(|tick| {
                    format!(
                        "deduped_count={} missed_count={} retry_scheduled_count={}\n",
                        tick.deduped_count, tick.missed_count, tick.retry_scheduled_count
                    )
                })
                .unwrap_or_default();
            let body = if runs.is_empty() {
                "scheduled_automation_runs: none".to_owned()
            } else {
                let rows = runs
                    .iter()
                    .map(format_scheduled_automation_run_row)
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("{count_line}{rows}")
            };
            frame.render_widget(
                Paragraph::new(body)
                    .block(
                        Block::default()
                            .title("Scheduled Automation Runs")
                            .borders(Borders::ALL),
                    )
                    .wrap(Wrap { trim: true }),
                frame.area(),
            );
        })
        .expect("draw scheduled automation runs");
    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

fn format_scheduled_automation_run_row(run: &ScheduledAutomationRunSnapshot) -> String {
    format!(
        concat!(
            "{} goal={} trigger={} state={} kind={} dedupe_key={}\n",
            "gate={} gate_reason={} blocked={} degraded={}\n",
            "graph_evidence_pointer={}"
        ),
        run.scheduled_automation_run_id,
        run.goal_id,
        run.watch_trigger_id,
        run.state,
        run.kind,
        run.dedupe_key,
        run.scheduler_gate_policy,
        non_empty_value(&run.scheduler_gate_reason, "none"),
        non_empty_value(&run.blocked_reason, "none"),
        non_empty_value(&run.degraded_reason, "none"),
        non_empty_value(&run.graph_evidence_pointer, "none"),
    )
}

pub fn render_skill_lifecycle_to_string(
    entries: &[SkillRegistryEntrySnapshot],
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| {
            let body = if entries.is_empty() {
                "No lifecycle skills".to_owned()
            } else {
                entries
                    .iter()
                    .map(|entry| {
                        let versions = entry
                            .versions
                            .iter()
                            .map(|version| {
                                if version.filesystem_provenance_kind.is_some() {
                                    format!(
                                        "v{} {} {}",
                                        version.version,
                                        version.rollout_state,
                                        format_skill_version_filesystem_provenance(
                                            version,
                                            entry.active_version_id.as_deref()
                                        )
                                    )
                                } else {
                                    format!(
                                        "v{} {} usage={} success={} failed={}",
                                        version.version,
                                        version.rollout_state,
                                        version.usage_count,
                                        version.successful_usage_count,
                                        version.failed_usage_count
                                    )
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(" | ");
                        format!(
                            "{} {} active={} {}",
                            entry.stable_name,
                            entry.state,
                            entry.active_version_id.clone().unwrap_or_default(),
                            versions
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            frame.render_widget(
                Paragraph::new(body).block(
                    Block::default()
                        .title("Skill lifecycle")
                        .borders(Borders::ALL),
                ),
                frame.area(),
            );
        })
        .expect("draw skill lifecycle");
    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

fn format_skill_version_filesystem_provenance(
    version: &crate::client::SkillVersionSnapshot,
    active_version_id: Option<&str>,
) -> String {
    let Some(kind) = version.filesystem_provenance_kind.as_deref() else {
        return String::new();
    };

    let mut parts = Vec::new();
    parts.push(format!("fs={kind}"));
    if let Some(package_name) = version.filesystem_package_name.as_deref() {
        parts.push(format!("package={package_name}"));
    }
    let short_hash = short_content_hash(&version.content_hash);
    if !short_hash.is_empty() {
        parts.push(format!("hash={short_hash}"));
    }
    if let Some(package_path) = version.filesystem_package_path.as_deref() {
        parts.push(format!("path={package_path}"));
    }
    if active_version_id == Some(version.skill_version_id.as_str())
        && version.rollout_state == "ACTIVE"
    {
        parts.push("export=ready".to_owned());
    }

    parts.join(" ")
}

fn short_content_hash(content_hash: &str) -> String {
    content_hash.chars().take(13).collect()
}

pub fn draw_transcript_dashboard(frame: &mut Frame, snapshot: &SessionTranscriptSnapshot) {
    frame.render_widget(
        Paragraph::new(
            snapshot
                .items
                .iter()
                .map(|item| format!("{}: {}", item.role, item.text))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .block(Block::default().title("Transcript").borders(Borders::ALL)),
        frame.area(),
    );
}

pub fn render_transcript_to_string(
    snapshot: &SessionTranscriptSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_transcript_dashboard(frame, snapshot))
        .expect("draw transcript panel");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_session_dashboard(
    frame: &mut Frame,
    session: &SessionSnapshot,
    transcript: &SessionTranscriptSnapshot,
) {
    let areas = Layout::vertical([Constraint::Length(6), Constraint::Min(6)]).split(frame.area());

    frame.render_widget(
        Paragraph::new(format!(
            "session: {}\nstate: {}\nlast_event: {}",
            session.session_id, session.lifecycle_state, session.last_event_type
        ))
        .block(Block::default().title("Session").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(
            transcript
                .items
                .iter()
                .map(|item| format!("{}: {}", item.role, item.text))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .block(Block::default().title("Transcript").borders(Borders::ALL)),
        areas[1],
    );
}

pub fn render_session_to_string(
    session: &SessionSnapshot,
    transcript: &SessionTranscriptSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_session_dashboard(frame, session, transcript))
        .expect("draw session panel");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_session_diagnostics_dashboard(
    frame: &mut Frame,
    snapshot: &SessionDiagnosticsSnapshot,
) {
    let show_tool_catalog = frame.area().height >= 34;
    let areas = if show_tool_catalog {
        Layout::vertical([
            Constraint::Length(6),
            Constraint::Length(9),
            Constraint::Length(5),
            Constraint::Min(8),
        ])
        .split(frame.area())
    } else {
        Layout::vertical([
            Constraint::Length(6),
            Constraint::Length(13),
            Constraint::Min(8),
        ])
        .split(frame.area())
    };

    frame.render_widget(
        Paragraph::new(format!(
            "session: {}\nstate: {}\nlast_event: {}\nlatest_task: {}",
            snapshot.session.session_id,
            snapshot.session.lifecycle_state,
            snapshot.session.last_event_type,
            snapshot
                .latest_task
                .as_ref()
                .map(|task| task.task_id.as_str())
                .unwrap_or("")
        ))
        .block(Block::default().title("Session").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(format!(
            "tool_budget: {}/{} | provider/model: {}/{}\nprovider_error: {}\nstreaming_evidence: {}\ncontext: {}\ncontext_effective_units before={} after={} apply={} degraded={}\nprofile: {} | learning: {}\nmemory: {}\nrecovery: {} | compression: {}\nexplain: {}\nlatest_tool: {}\nlatest_approval: {}\napproval_safety: {}\nlatest_background: {}",
            snapshot.budget_usage.consumed_tool_units,
            snapshot.budget_usage.max_tool_units,
            snapshot.active_provider.as_deref().unwrap_or(""),
            snapshot.active_model.as_deref().unwrap_or(""),
            format_provider_error(
                snapshot.latest_provider_error_category.as_deref(),
                snapshot.latest_provider_error_provider.as_deref(),
                snapshot.latest_provider_error_model.as_deref(),
                snapshot.latest_provider_error_message.as_deref(),
                snapshot.latest_provider_error_note.as_deref(),
            ),
            format_streaming_evidence(snapshot),
            match (
                snapshot.latest_context_pressure_state.as_deref(),
                snapshot.latest_context_used_units,
                snapshot.latest_context_max_units
            ) {
                (Some(state), Some(used), Some(max)) => format!("{state} {used}/{max}"),
                (Some(state), _, _) => state.to_owned(),
                _ => String::new(),
            },
            snapshot
                .context_effective_units_before
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_owned()),
            snapshot
                .context_effective_units_after
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_owned()),
            snapshot.reduction_apply_mode.as_deref().unwrap_or("unknown"),
            snapshot
                .reduction_apply_degraded_reason
                .as_deref()
                .unwrap_or("none"),
            format_profile_context(
                snapshot.profile_context_state.as_deref(),
                snapshot.profile_context_count,
            ),
            format_learning_diagnostics(snapshot),
            format_memory_signal(
                snapshot.memory_recall_state.as_deref(),
                snapshot.memory_recall_count,
                snapshot.memory_write_state.as_deref(),
                snapshot.latest_memory_recall_summary.as_deref(),
                &snapshot.memory_recall_citations,
            ),
            match (
                snapshot.recovery_projection_state.as_deref(),
                snapshot.latest_compression_summary.as_deref()
            ) {
                (Some(recovery), Some(compression)) => format!("{recovery} {compression}"),
                (Some(recovery), None) => recovery.to_owned(),
                _ => String::new(),
            },
            format_compression_retry_surface(snapshot),
            format_explainability_summary(
                snapshot.latest_failure_chain.as_deref(),
                snapshot.latest_stuck_reason.as_deref(),
                snapshot.latest_recovery_path.as_deref(),
                snapshot.latest_replay_rebuild_source.as_deref(),
            ),
            format_latest_tool_outcome(snapshot),
            snapshot
                .latest_approval
                .as_ref()
                .map(|approval| approval.approval_state.as_str())
                .unwrap_or(""),
            snapshot
                .latest_approval
                .as_ref()
                .map(format_approval_safety_summary)
                .unwrap_or_default(),
            snapshot
                .latest_background_job
                .as_ref()
                .map(|job| job.lifecycle_state.as_str())
                .unwrap_or("")
        ))
        .block(Block::default().title("Diagnostics").borders(Borders::ALL)),
        areas[1],
    );

    if show_tool_catalog {
        frame.render_widget(
            Paragraph::new(format_tool_diagnostics(snapshot))
                .block(Block::default().title("Tool Catalog").borders(Borders::ALL)),
            areas[2],
        );
    }

    frame.render_widget(
        Paragraph::new(
            snapshot
                .runtime_events
                .iter()
                .map(|event| format!("{} {}", event.sequence_no, event.event_type))
                .chain(format_memory_operator_diagnostics(snapshot).into_iter())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .block(
            Block::default()
                .title("Runtime Events")
                .borders(Borders::ALL),
        ),
        areas[if show_tool_catalog { 3 } else { 2 }],
    );
}

pub fn render_session_diagnostics_to_terminal(snapshot: &SessionDiagnosticsSnapshot) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_session_diagnostics_dashboard(frame, snapshot))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_session_diagnostics_to_string(
    snapshot: &SessionDiagnosticsSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_session_diagnostics_dashboard(frame, snapshot))
        .expect("draw session diagnostics");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_task_diagnostics_dashboard(frame: &mut Frame, snapshot: &TaskDiagnosticsSnapshot) {
    let areas = Layout::vertical([
        Constraint::Length(5),
        Constraint::Length(9),
        Constraint::Min(8),
    ])
    .split(frame.area());

    frame.render_widget(
        Paragraph::new(format!(
            "task: {}\nstate: {}\nsession: {}",
            snapshot.task.task_id, snapshot.task.lifecycle_state, snapshot.task.session_id
        ))
        .block(Block::default().title("Task").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(format!(
            "latest_approval: {}\napproval_safety: {}\nchannel_source: {}\ndraft_follow_up: {}\nexplain: {}\nbackground_jobs: {}\ntool_calls: {}",
            snapshot
                .latest_approval
                .as_ref()
                .map(|approval| approval.approval_state.as_str())
                .unwrap_or(""),
            snapshot
                .latest_approval
                .as_ref()
                .map(format_approval_safety_summary)
                .unwrap_or_default(),
            snapshot
                .channel_prompt_evidence
                .as_ref()
                .map(format_channel_prompt_evidence_summary)
                .unwrap_or_default(),
            snapshot
                .draft_follow_up_resume
                .as_ref()
                .map(format_draft_follow_up_resume_summary)
                .unwrap_or_default(),
            format_explainability_summary(
                non_empty_str(&snapshot.latest_failure_chain),
                non_empty_str(&snapshot.latest_stuck_reason),
                non_empty_str(&snapshot.latest_recovery_path),
                non_empty_str(&snapshot.latest_replay_rebuild_source),
            ),
            snapshot
                .background_jobs
                .iter()
                .map(|job| format!("{} {}", job.job_type, job.lifecycle_state))
                .collect::<Vec<_>>()
                .join(", "),
            {
                let mut projection_session =
                    zen_agent_presentation::ProjectionSession::new("tui:task-tool-calls");
                snapshot
                    .tool_calls
                    .iter()
                    .map(|call| {
                        let document = zen_agent_presentation::project_tool_call(
                            call,
                            &mut projection_session,
                        );
                        crate::presentation::tool_diagnostics_item(&document)
                            .expect("tool projector must emit a tool call block")
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        ))
        .block(Block::default().title("Diagnostics").borders(Borders::ALL)),
        areas[1],
    );

    frame.render_widget(
        Paragraph::new(
            snapshot
                .task_events
                .iter()
                .map(|event| format!("{} {}", event.sequence_no, event.event_type))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .block(Block::default().title("Task Events").borders(Borders::ALL)),
        areas[2],
    );
}

pub fn render_task_diagnostics_to_terminal(snapshot: &TaskDiagnosticsSnapshot) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_task_diagnostics_dashboard(frame, snapshot))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_task_diagnostics_to_string(
    snapshot: &TaskDiagnosticsSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_task_diagnostics_dashboard(frame, snapshot))
        .expect("draw task diagnostics");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_channel_prompt_evidence_for_test(
    snapshot: &ChannelPromptEvidenceSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(format_channel_prompt_evidence_summary(snapshot)).block(
                    Block::default()
                        .title("Channel Source")
                        .borders(Borders::ALL),
                ),
                frame.area(),
            );
        })
        .expect("draw channel prompt evidence");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_draft_follow_up_resume_for_test(
    snapshot: &DraftFollowUpResumeSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(format_draft_follow_up_resume_summary(snapshot)).block(
                    Block::default()
                        .title("Draft Follow-Up")
                        .borders(Borders::ALL),
                ),
                frame.area(),
            );
        })
        .expect("draw draft follow-up resume");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_aggregated_diagnostics_dashboard(
    frame: &mut Frame,
    snapshot: &AggregatedDiagnosticsSnapshot,
) {
    let areas = Layout::vertical([
        Constraint::Length(5),
        Constraint::Length(17),
        Constraint::Min(6),
    ])
    .split(frame.area());

    frame.render_widget(
        Paragraph::new(format!(
            "scope: {}\nsession: {}\ngoal: {}\nchannel: {}",
            snapshot.scope_kind,
            snapshot.session_id.as_deref().unwrap_or(""),
            snapshot.goal_id.as_deref().unwrap_or(""),
            snapshot.channel_adapter_id.as_deref().unwrap_or("")
        ))
        .block(
            Block::default()
                .title("Aggregated Diagnostics")
                .borders(Borders::ALL),
        ),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(format!(
            concat!(
                "active_goal: {}\n",
                "latest_task: {}\n",
                "channel_source: {} {} {}\n",
                "delivery: {}\n",
                "autonomy: {}\n",
                "draft: {} {}\n",
                "follow_ups: {} ready={} triggers={} memory_links={}\n",
                "memory_evidence: {} pending={} latest={} source={} lifecycle={}\n",
                "learning_intents: {} pending={} latest={}/{}\n",
                "prompt_guard: verdict={} reason={}\n",
                "tool_compaction: rule={} bytes={}/{} degraded={}\n",
                "tools: registered={} visible={} conflicts={} toolsets={}\n",
                "schedule_intents: {} pending={} latest={} state={} next_due={}\n",
                "recurring_triggers: {} due={} latest={} gate={} reason={} next_due={}\n",
                "scheduled_automation: {} latest={} state={} kind={} decision={} degraded={}"
            ),
            snapshot.active_goal_id.as_deref().unwrap_or(""),
            snapshot.latest_task_id.as_deref().unwrap_or(""),
            snapshot.latest_channel_adapter_id.as_deref().unwrap_or(""),
            snapshot.latest_channel_thread_id.as_deref().unwrap_or(""),
            snapshot.latest_channel_message_id.as_deref().unwrap_or(""),
            snapshot
                .latest_channel_delivery_state
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_autonomy_decision_kind
                .as_deref()
                .unwrap_or(""),
            snapshot.latest_draft_status.as_deref().unwrap_or(""),
            snapshot.latest_draft_task_id.as_deref().unwrap_or(""),
            snapshot.follow_up_count,
            snapshot.ready_follow_up_count,
            snapshot.watch_trigger_count,
            snapshot.goal_memory_link_count,
            snapshot.memory_evidence_chunk_count,
            snapshot.memory_evidence_pending_review_count,
            snapshot
                .latest_memory_evidence_chunk_id
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_memory_evidence_source_kind
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_memory_evidence_lifecycle_state
                .as_deref()
                .unwrap_or(""),
            snapshot.learning_intent_count,
            snapshot.pending_learning_intent_count,
            snapshot
                .latest_learning_intent_kind
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_learning_intent_state
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_prompt_guard_verdict
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_prompt_guard_reason_code
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_tool_compaction_rule_id
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_tool_compaction_original_bytes
                .unwrap_or_default(),
            snapshot
                .latest_tool_compaction_compacted_bytes
                .unwrap_or_default(),
            snapshot
                .tool_compaction_degraded_reason
                .as_deref()
                .unwrap_or(""),
            snapshot.tool_registered_count,
            snapshot.tool_visible_count,
            snapshot.tool_conflict_count,
            snapshot.toolsets.join(", "),
            snapshot.schedule_intent_count,
            snapshot.pending_schedule_intent_count,
            snapshot.latest_schedule_intent_id.as_deref().unwrap_or(""),
            snapshot
                .latest_schedule_intent_state
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_schedule_next_due_at
                .as_deref()
                .unwrap_or(""),
            snapshot.recurring_trigger_count,
            snapshot.due_recurring_trigger_count,
            snapshot
                .latest_recurring_trigger_id
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_scheduler_gate_policy
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_scheduler_gate_reason
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_recurring_next_due_at
                .as_deref()
                .unwrap_or(""),
            snapshot.scheduled_automation_run_count,
            snapshot
                .latest_scheduled_automation_run_id
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_scheduled_automation_state
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_scheduled_automation_kind
                .as_deref()
                .unwrap_or(""),
            snapshot
                .latest_scheduled_automation_autonomy_decision_kind
                .as_deref()
                .unwrap_or(""),
            snapshot
                .scheduled_automation_degraded_reason
                .as_deref()
                .unwrap_or(""),
        ))
        .block(Block::default().title("Summary").borders(Borders::ALL)),
        areas[1],
    );

    let links = snapshot
        .goal_memory_links
        .iter()
        .map(|link| {
            format!(
                "{} | {} | {}",
                link.kind, link.source_id, link.source_description
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let degraded = if snapshot.degraded_sections.is_empty() {
        String::new()
    } else {
        format!("degraded: {}\n", snapshot.degraded_sections.join(","))
    };
    frame.render_widget(
        Paragraph::new(format!("{degraded}{links}"))
            .block(Block::default().title("Goal Memory").borders(Borders::ALL)),
        areas[2],
    );
}

pub fn render_aggregated_diagnostics_to_terminal(
    snapshot: &AggregatedDiagnosticsSnapshot,
) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_aggregated_diagnostics_dashboard(frame, snapshot))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_aggregated_diagnostics_for_test(
    snapshot: &AggregatedDiagnosticsSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_aggregated_diagnostics_dashboard(frame, snapshot))
        .expect("draw aggregated diagnostics");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_chat_workflow(frame: &mut Frame, snapshot: &ChatWorkflowSnapshot) {
    let areas = Layout::vertical([
        Constraint::Length(10),
        Constraint::Length(4),
        Constraint::Min(12),
        Constraint::Length(4),
    ])
    .split(frame.area());

    let task = snapshot.latest_task.as_ref();
    let approval = snapshot.latest_approval.as_ref();

    frame.render_widget(
        Paragraph::new(format!(
            "session: {} | state: {}\nlast_event: {} | events: {}\nlatest_task: {} {}\napproval: {} {}\napproval_safety: {}\n{}\n{}\napproval_note: {} | background: {}",
            snapshot.session.session_id,
            snapshot.session.lifecycle_state,
            snapshot.session.last_event_type,
            snapshot
                .runtime_events
                .iter()
                .rev()
                .take(5)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(|event| event.event_type.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            task.map(|task| task.task_id.as_str()).unwrap_or(""),
            task.map(|task| task.lifecycle_state.as_str()).unwrap_or(""),
            approval
                .map(|approval| approval.approval_request_id.as_str())
                .unwrap_or(""),
            approval
                .map(|approval| approval.approval_state.as_str())
                .unwrap_or(""),
            approval
                .map(format_approval_safety_line1)
                .unwrap_or_default(),
            approval
                .map(format_approval_safety_line2)
                .unwrap_or_default(),
            approval
                .map(format_approval_safety_line3)
                .unwrap_or_default(),
            approval
                .map(|approval| approval.resolution_note.as_str())
                .unwrap_or(""),
            task.map(|task| task.latest_background_job_state.as_str())
                .unwrap_or("")
        ))
        .block(Block::default().title("Chat").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(
            snapshot
                .transcript
                .items
                .iter()
                .map(|item| format!("{}: {}", item.role, item.text))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .block(Block::default().title("Transcript").borders(Borders::ALL)),
        areas[1],
    );

    frame.render_widget(
        Paragraph::new(format!(
            "tool_budget: {}/{}\nprovider/model: {}/{} | streaming={} | tool_calls={} | max_context={}\nprovider_error: {}\ncontext: {}\nprofile: {}\nmemory: {}\nrecovery: {}\n{}\nruntime_events:\n{}",
            snapshot.budget_usage.consumed_tool_units,
            snapshot.budget_usage.max_tool_units,
            snapshot.active_provider.as_deref().unwrap_or(""),
            snapshot.active_model.as_deref().unwrap_or(""),
            snapshot.active_streaming_state.as_deref().unwrap_or(""),
            snapshot.active_tool_calls_state.as_deref().unwrap_or(""),
            snapshot
                .active_max_context_units
                .map(|v| v.to_string())
                .unwrap_or_default(),
            format_provider_error(
                snapshot.latest_provider_error_category.as_deref(),
                snapshot.latest_provider_error_provider.as_deref(),
                snapshot.latest_provider_error_model.as_deref(),
                snapshot.latest_provider_error_message.as_deref(),
                snapshot.latest_provider_error_note.as_deref(),
            ),
            match (
                snapshot.latest_context_pressure_state.as_deref(),
                snapshot.latest_context_used_units,
                snapshot.latest_context_max_units
            ) {
                (Some(state), Some(used), Some(max)) => format!("{state} {used}/{max}"),
                (Some(state), _, _) => state.to_owned(),
                _ => String::new(),
            },
            format_profile_context(
                snapshot.profile_context_state.as_deref(),
                snapshot.profile_context_count,
            ),
            format_memory_signal(
                snapshot.memory_recall_state.as_deref(),
                snapshot.memory_recall_count,
                snapshot.memory_write_state.as_deref(),
                snapshot.latest_memory_recall_summary.as_deref(),
                &snapshot.memory_recall_citations,
            ),
            match (
                snapshot.recovery_projection_state.as_deref(),
                snapshot.latest_compression_summary.as_deref()
            ) {
                (Some(recovery), Some(compression)) => format!("{recovery} {compression}"),
                (Some(recovery), None) => recovery.to_owned(),
                _ => String::new(),
            },
            format_explainability_lines(
                snapshot.latest_failure_chain.as_deref(),
                snapshot.latest_stuck_reason.as_deref(),
                snapshot.latest_recovery_path.as_deref(),
                snapshot.latest_replay_rebuild_source.as_deref(),
            ),
            snapshot
                .runtime_events
                .iter()
                .map(|event| format!("{} {}", event.sequence_no, event.event_type))
                .collect::<Vec<_>>()
                .join("\n")
        ))
        .block(Block::default().title("Diagnostics").borders(Borders::ALL)),
        areas[2],
    );

    frame.render_widget(
        Paragraph::new("composer: ")
            .block(Block::default().title("Composer").borders(Borders::ALL)),
        areas[3],
    );
}

pub fn interactive_chat_transcript_text(state: &InteractiveChatState) -> String {
    if state.assistant_stream_text.is_empty() {
        state.transcript_lines.join("\n")
    } else if state.transcript_lines.is_empty() {
        state.assistant_stream_text.clone()
    } else {
        format!(
            "{}\nassistant(stream): {}",
            state.transcript_lines.join("\n"),
            state.assistant_stream_text
        )
    }
}

/// Max scroll offset for the interactive chat transcript viewport.
/// `terminal_size` is the full terminal size; layout mirrors `draw_interactive_chat`.
pub fn interactive_chat_transcript_max_scroll(
    state: &InteractiveChatState,
    terminal_size: ratatui::layout::Size,
) -> u16 {
    let area = ratatui::layout::Rect::new(0, 0, terminal_size.width, terminal_size.height);
    let composer_line_count = state.composer.lines.len().saturating_add(2);
    let composer_height = ((composer_line_count as u16) + 2).clamp(4, 8);
    let header_height = if state.skill_warning_line.is_some() {
        12
    } else {
        11
    };
    let areas = Layout::vertical([
        Constraint::Length(header_height),
        Constraint::Min(8),
        Constraint::Length(7),
        Constraint::Length(composer_height),
    ])
    .split(area);
    let transcript = interactive_chat_transcript_text(state);
    let viewport_width = areas[1].width.saturating_sub(3) as usize;
    let viewport_height = areas[1].height.saturating_sub(2) as usize;
    visual_rows(&transcript, viewport_width)
        .len()
        .saturating_sub(viewport_height)
        .min(u16::MAX as usize) as u16
}

pub fn draw_interactive_chat(frame: &mut Frame, state: &InteractiveChatState) {
    let mut composer_lines = Vec::new();
    for (idx, line) in state.composer.lines.iter().enumerate() {
        let prefix = if idx == 0 { "composer: " } else { "          " };
        composer_lines.push(format!("{prefix}{line}"));
    }
    composer_lines.push("keys: Ctrl+A approve | Ctrl+D deny".to_owned());
    composer_lines.push(format!("status: {}", state.status_line));
    let composer_height = (composer_lines.len() as u16 + 2).clamp(4, 8);

    let header_height = if state.skill_warning_line.is_some() {
        12
    } else {
        11
    };
    let areas = Layout::vertical([
        Constraint::Length(header_height),
        Constraint::Min(8),
        Constraint::Length(7),
        Constraint::Length(composer_height),
    ])
    .split(frame.area());

    let transcript = interactive_chat_transcript_text(state);
    let transcript_viewport_width = areas[1].width.saturating_sub(3) as usize;
    let transcript_viewport_height = areas[1].height.saturating_sub(2) as usize;
    let transcript_rows = visual_rows(&transcript, transcript_viewport_width);
    let transcript_line_count = transcript_rows.len();
    let transcript_max_scroll = transcript_line_count
        .saturating_sub(transcript_viewport_height)
        .min(u16::MAX as usize) as u16;
    let transcript_scroll = state.current_transcript_scroll(transcript_max_scroll);
    let runtime_event_lines = state
        .runtime_events
        .iter()
        .rev()
        .take(5)
        .rev()
        .map(|event| format!("{} {}", event.sequence_no, event.event_type))
        .collect::<Vec<_>>()
        .join("\n");
    let skill_warning_line = state
        .skill_warning_line
        .as_deref()
        .map(|warning| format!("\nskill warning: {warning}"))
        .unwrap_or_default();

    frame.render_widget(
        Paragraph::new(format!(
            "session: {} | latest_sequence: {}\ntask: {} {}\napproval: {} {}\napproval_safety: {}\n{}{}\ncontext: {}\nmemory: {}\nrecovery: {}\nbudget: {}/{}",
            state.session_id,
            state.latest_sequence_no,
            state.latest_task_id.as_deref().unwrap_or(""),
            state.latest_task_state.as_deref().unwrap_or(""),
            state.latest_approval_request_id.as_deref().unwrap_or(""),
            state.latest_approval_state.as_deref().unwrap_or(""),
            format_interactive_approval_safety_summary(state),
            state.skill_status_line,
            skill_warning_line,
            state.latest_context_signal.as_deref().unwrap_or(""),
            state.latest_memory_signal.as_deref().unwrap_or(""),
            state.latest_recovery_signal.as_deref().unwrap_or(""),
            state.consumed_tool_units,
            state.max_tool_units
        ))
        .block(Block::default().title("Interactive Chat").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(transcript_rows.join("\n"))
            .wrap(Wrap { trim: false })
            .scroll((transcript_scroll, 0))
            .block(Block::default().title("Transcript").borders(Borders::ALL)),
        areas[1],
    );
    if transcript_line_count > transcript_viewport_height {
        let mut transcript_scrollbar =
            ScrollbarState::new(transcript_line_count).position(transcript_scroll as usize);
        frame.render_stateful_widget(
            Scrollbar::default()
                .orientation(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None),
            areas[1],
            &mut transcript_scrollbar,
        );
    }

    frame.render_widget(
        Paragraph::new(format!(
            "tool_activity:\n{}\n\nrecent_events:\n{}",
            state.latest_tool_activity.join("\n"),
            runtime_event_lines
        ))
        .block(Block::default().title("Activity").borders(Borders::ALL)),
        areas[2],
    );

    frame.render_widget(
        Paragraph::new(composer_lines.join("\n"))
            .block(Block::default().title("Composer").borders(Borders::ALL)),
        areas[3],
    );
}

pub fn visual_rows(text: &str, width: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let width = width.max(1);
    let mut rows = Vec::new();

    for logical_line in text.split('\n') {
        if logical_line.is_empty() {
            rows.push(String::new());
            continue;
        }

        let mut row = String::new();
        let mut row_width = 0usize;
        for ch in logical_line.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
            if !row.is_empty() && ch_width > 0 && row_width.saturating_add(ch_width) > width {
                rows.push(std::mem::take(&mut row));
                row_width = 0;
            }
            row.push(ch);
            row_width = row_width.saturating_add(ch_width);
        }
        if !row.is_empty() {
            rows.push(row);
        }
    }

    rows
}

#[cfg(test)]
mod visual_row_tests {
    use super::{
        interactive_chat_transcript_max_scroll, visual_rows, InteractiveChatState,
        TranscriptScrollPosition,
    };

    #[test]
    fn visual_rows_wrap_ascii_explicit_newlines_and_empty_lines() {
        assert_eq!(visual_rows("abcdef\n\nxy", 3), vec!["abc", "def", "", "xy"]);
        assert!(visual_rows("", 3).is_empty());
    }

    #[test]
    fn visual_rows_use_terminal_width_for_cjk() {
        assert_eq!(visual_rows("甲乙丙", 4), vec!["甲乙", "丙"]);
        assert_eq!(visual_rows("甲", 0), vec!["甲"]);
    }

    #[test]
    fn transcript_scroll_position_preserves_offset_and_restores_follow_bottom() {
        let mut state = InteractiveChatState::for_session("session-1".to_owned());
        assert_eq!(
            state.transcript_scroll_position,
            TranscriptScrollPosition::FollowBottom
        );

        state.scroll_transcript_up(10, 30);
        assert_eq!(
            state.transcript_scroll_position,
            TranscriptScrollPosition::Offset(20)
        );

        state.scroll_transcript_down(10, 30);
        assert_eq!(
            state.transcript_scroll_position,
            TranscriptScrollPosition::FollowBottom
        );
        assert_eq!(state.current_transcript_scroll(30), 30);
    }

    #[test]
    fn transcript_absolute_offset_does_not_move_when_content_grows() {
        let mut state = InteractiveChatState::for_session("session-1".to_owned());
        state.scroll_transcript_top();
        state.scroll_transcript_down(10, 30);
        assert_eq!(state.current_transcript_scroll(30), 10);
        assert_eq!(state.current_transcript_scroll(50), 10);
    }

    #[test]
    fn interactive_chat_max_scroll_counts_wrapped_cjk_and_newlines() {
        let mut state = InteractiveChatState::for_session("session-1".to_owned());
        state.transcript_lines = vec![(0..30)
            .map(|index| format!("甲乙-{index:02}"))
            .collect::<Vec<_>>()
            .join("\n")];

        let narrow = interactive_chat_transcript_max_scroll(
            &state,
            ratatui::layout::Size {
                width: 24,
                height: 30,
            },
        );
        let wide = interactive_chat_transcript_max_scroll(
            &state,
            ratatui::layout::Size {
                width: 100,
                height: 30,
            },
        );
        assert!(narrow >= wide);
        assert!(wide > 0);
    }
}

pub fn render_chat_workflow_to_terminal(snapshot: &ChatWorkflowSnapshot) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_chat_workflow(frame, snapshot))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_chat_workflow_to_string(
    snapshot: &ChatWorkflowSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_chat_workflow(frame, snapshot))
        .expect("draw chat workflow");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_provider_status_for_test(snapshot: &ProviderStatusSnapshot) -> String {
    let fallback_routes = if snapshot.fallback_routes.is_empty() {
        "none".to_owned()
    } else {
        snapshot
            .fallback_routes
            .iter()
            .map(|route| format!("{}/{}", route.provider, route.model))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let latest_provider_error = if snapshot.latest_provider_error_category.is_empty() {
        String::new()
    } else if snapshot.latest_provider_error_message.is_empty() {
        snapshot.latest_provider_error_category.clone()
    } else {
        format!(
            "{}: {}",
            snapshot.latest_provider_error_category, snapshot.latest_provider_error_message
        )
    };
    let backend = TestBackend::new(160, 24);
    let mut terminal = Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(format!(
                    "provider: {}\nprovider_family: {}\napi_format: {}\napi_version: {}\nactive_model: {}\nstreaming: {}\ntool_calls: {}\nmax_context_units: {}\nstreaming_state: {}\ntool_calls_state: {}\ntool_calls_unsupported_reason: {}\nruntime_implementation: {}\nactive_route: {}\nfallback_routes: {}\nstreaming_mode: {}\ncatalog_validation_state: {}\nrollback_hint: {}\nlatest_provider_check: {}\nlatest_provider_fallback: {}\nlatest_provider_error: {}",
                    snapshot.provider,
                    snapshot.provider_family,
                    snapshot.api_format,
                    snapshot.api_version.clone().unwrap_or_default(),
                    snapshot.active_model,
                    snapshot.streaming,
                    snapshot.tool_calls,
                    snapshot
                        .max_context_units
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                    snapshot.streaming_state,
                    snapshot.tool_calls_state,
                    snapshot
                        .tool_calls_unsupported_reason
                        .clone()
                        .unwrap_or_default(),
                    snapshot.runtime_implementation,
                    snapshot.active_route_summary,
                    fallback_routes,
                    snapshot.streaming_mode,
                    snapshot.catalog_validation_state,
                    snapshot.rollback_hint,
                    snapshot.latest_provider_check_status,
                    snapshot.latest_provider_fallback_summary,
                    latest_provider_error
                ))
                .block(Block::default().title("Provider").borders(Borders::ALL)),
                frame.area(),
            )
        })
        .expect("draw provider status");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_mcp_authorization_for_test(authorization: &McpAuthorizationSnapshot) -> String {
    format!(
        "mcp.authorization {} grant={} state={} reason={} job={} job_state={} binding={} next_action={} redaction={}\n",
        authorization.server_id,
        empty_or(&authorization.grant_type, "device_authorization"),
        authorization.state,
        authorization.reason_code,
        authorization.job_id,
        authorization.job_state,
        empty_as_none(&authorization.binding_digest),
        authorization.next_action,
        authorization.redaction_marker,
    )
}

fn empty_or<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() {
        fallback
    } else {
        value
    }
}

fn empty_as_none(value: &str) -> &str {
    if value.is_empty() {
        "none"
    } else {
        value
    }
}

pub fn render_mcp_registry_apply_for_test(
    snapshot: &crate::client::McpRegistryApplySnapshot,
) -> String {
    format!(
        "mcp_registry_apply: state={} reason_code={} config_revision={} next_action={} redaction_marker={}",
        snapshot.state,
        snapshot.reason_code,
        snapshot.config_revision.as_deref().unwrap_or_default(),
        snapshot.next_action,
        snapshot.redaction_marker,
    )
}

pub fn render_managed_runtime_statuses_for_test(
    snapshots: &[ManagedRuntimeStatusSnapshot],
) -> String {
    if snapshots.is_empty() {
        return "Managed runtimes: none\n".to_owned();
    }
    snapshots
        .iter()
        .map(|runtime| {
            let latest_bootstrap = match (
                runtime.latest_bootstrap_state.as_deref(),
                runtime.latest_bootstrap_reason_code.as_deref(),
                runtime.latest_bootstrap_source.as_deref(),
            ) {
                (None, None, None) => "none".to_owned(),
                (state, reason, source) => format!(
                    "state:{} reason:{} source:{} cache:{} checksum:{} source_label:{} path_label:{}",
                    state.unwrap_or(""),
                    reason.unwrap_or(""),
                    source.unwrap_or(""),
                    runtime
                        .latest_bootstrap_cache_key
                        .as_deref()
                        .unwrap_or(""),
                    runtime
                        .latest_bootstrap_checksum_state
                        .as_deref()
                        .unwrap_or(""),
                    runtime
                        .latest_bootstrap_download_source_label
                        .as_deref()
                        .unwrap_or(""),
                    runtime
                        .latest_bootstrap_path_label
                        .as_deref()
                        .unwrap_or(""),
                ),
            };
            format!(
                concat!(
                    "runtime {kind} enabled={enabled} required={required} state={state} ",
                    "source={source} reason={reason} resolved={resolved} path_label={path_label} ",
                    "cache={cache} checksum={checksum} source_label={source_label} ",
                    "side_effects={side_effects} latest_bootstrap={latest_bootstrap} hint={hint}"
                ),
                kind = runtime.runtime_kind,
                enabled = runtime.enabled,
                required = runtime.required_version,
                state = runtime.resolution_state,
                source = runtime.resolution_source,
                reason = runtime.reason_code,
                resolved = runtime.resolved_version.as_deref().unwrap_or(""),
                path_label = runtime.path_label.as_deref().unwrap_or(""),
                cache = runtime.cache_key.as_deref().unwrap_or(""),
                checksum = runtime.checksum_state.as_deref().unwrap_or(""),
                source_label = runtime.download_source_label.as_deref().unwrap_or(""),
                side_effects = runtime.side_effects,
                latest_bootstrap = latest_bootstrap,
                hint = runtime.operator_hint.as_deref().unwrap_or(""),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn render_runtime_source_policies_for_test(policies: &[RuntimeSourcePolicySnapshot]) -> String {
    if policies.is_empty() {
        return "Runtime source policies: none\n".to_owned();
    }
    policies
        .iter()
        .map(|policy| {
            let rules = if policy.rules.is_empty() {
                "rules=none".to_owned()
            } else {
                policy
                    .rules
                    .iter()
                    .map(|rule| {
                        format!(
                            "source={} prefix={} checksum={} platforms={}",
                            rule.source_label,
                            rule.url_prefix,
                            rule.required_checksum,
                            rule.supported_platforms.join(",")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            format!(
                "policy {} enabled={} offline={} {}",
                policy.policy_id, policy.enabled, policy.offline_mode, rules
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn render_dependency_preparation_for_test(
    status: &DependencyPreparationSnapshot,
    proposal: Option<&DependencyPreparationProposalSnapshot>,
    run: Option<&DependencyPreparationRunResult>,
) -> String {
    let mut lines = vec![format!(
        "dependency manager={} state={} reason={} manifest={} lockfile={} root={} hint={}",
        status.manager,
        status.state,
        status.reason_code,
        status.manifest_path_label,
        status.lockfile_path_label.as_deref().unwrap_or(""),
        status.dependency_root_label.as_deref().unwrap_or(""),
        status.operator_hint.as_deref().unwrap_or("")
    )];
    if let Some(proposal) = proposal {
        let command = proposal
            .command
            .as_ref()
            .map(|command| format!("{} {}", command.executable, command.args.join(" ")))
            .unwrap_or_else(|| "none".to_owned());
        lines.push(format!(
            "proposal={} state={} reason={} command={} impact={} sandbox={} approval={} run_policy={} review={}",
            proposal.proposal_id,
            proposal.state,
            proposal.reason_code,
            command,
            proposal.workspace_impact_summary,
            proposal.required_sandbox_capabilities.join(","),
            proposal.requires_approval,
            proposal.run_policy,
            proposal.review_decision.as_deref().unwrap_or("")
        ));
    }
    if let Some(run) = run {
        lines.push(format!(
            "run proposal={} state={} reason={} message={}",
            run.proposal_id, run.state, run.reason_code, run.message
        ));
    }
    lines.join("\n") + "\n"
}

pub fn render_runtime_cache_entries_for_test(entries: &[RuntimeCacheEntrySnapshot]) -> String {
    if entries.is_empty() {
        return "Runtime cache: none\n".to_owned();
    }
    entries
        .iter()
        .map(|entry| {
            format!(
                concat!(
                    "runtime cache {cache_key} kind={kind} required={required} resolved={resolved} ",
                    "manifest={manifest} verification={verification} checksum={checksum} ",
                    "source_label={source_label} path_label={path_label} reason={reason} hint={hint}"
                ),
                cache_key = entry.cache_key,
                kind = entry.runtime_kind,
                required = entry.required_version,
                resolved = entry.resolved_version.as_deref().unwrap_or(""),
                manifest = entry.manifest_status,
                verification = entry.verification_state.as_deref().unwrap_or(""),
                checksum = entry.checksum_state.as_deref().unwrap_or(""),
                source_label = entry.source_label.as_deref().unwrap_or(""),
                path_label = entry.path_label,
                reason = entry.reason_code,
                hint = entry.operator_hint.as_deref().unwrap_or(""),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn render_runtime_cache_prune_proposal_for_test(
    proposal: &RuntimeCachePruneProposalSnapshot,
) -> String {
    let entries = proposal
        .entries
        .iter()
        .map(|entry| entry.cache_key.as_str())
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "runtime cache prune proposal={} dry_run={} reason={} requires_operator_intent={} entries={}\n",
        proposal.proposal_id,
        proposal.dry_run,
        proposal.reason_code,
        proposal.requires_operator_intent,
        entries,
    )
}

pub fn render_runtime_cache_cleanup_for_test(
    evidence: &RuntimeCacheCleanupEvidenceSnapshot,
) -> String {
    format!(
        "runtime cache cleanup proposal={} applied={} reason={} deleted={} skipped={} hint={}\n",
        evidence.proposal_id,
        evidence.applied,
        evidence.reason_code,
        evidence.deleted_cache_keys.join(","),
        evidence.skipped_cache_keys.join(","),
        evidence.operator_hint.as_deref().unwrap_or(""),
    )
}

pub fn render_provider_profiles_for_test(
    active_profile_name: &str,
    profiles: &[ProviderProfileSnapshot],
) -> String {
    let backend = TestBackend::new(100, 18);
    let mut terminal = Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| {
            let mut lines = vec![format!("active_profile: {active_profile_name}")];
            for profile in profiles {
                let latest_check = profile.latest_check.as_ref();
                lines.push(format!(
                    "profile: {} provider={} family={} api_format={} api_version={} endpoint={} active_model={} readiness={} context={}/{} credential_ref={} latest_check={} redaction_marker={}",
                    profile.profile_name,
                    profile.provider,
                    profile.provider_family,
                    profile.api_format,
                    profile.api_version.clone().unwrap_or_default(),
                    profile.endpoint_posture,
                    profile.active_model,
                    profile.readiness_state,
                    profile.auto_compact_threshold,
                    profile.max_context_units,
                    profile.credential_ref.clone().unwrap_or_default(),
                    latest_check
                        .map(|check| check.reason_code.as_str())
                        .unwrap_or(""),
                    latest_check
                        .map(|check| check.redaction_marker.as_str())
                        .unwrap_or(""),
                ));
            }
            frame.render_widget(
                Paragraph::new(lines.join("\n"))
                    .block(Block::default().title("Provider Profiles").borders(Borders::ALL))
                    .wrap(Wrap { trim: false }),
                frame.area(),
            )
        })
        .expect("draw provider profiles");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_external_source_trust_for_test(
    policies: &[ExternalSourceTrustPolicySnapshot],
) -> String {
    let backend = TestBackend::new(120, 18);
    let mut terminal = Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| {
            let lines = policies
                .iter()
                .map(|policy| {
                    format!(
                        concat!(
                            "{}:{} readiness={} scopes={} transports={} secret_injection={} diagnostics={} redaction={}"
                        ),
                        policy.source_kind,
                        policy.source_id,
                        policy.readiness_state,
                        policy.allowed_credential_scopes.join(","),
                        policy.allowed_transports.join(","),
                        policy.secret_injection_mode,
                        policy.diagnostics_visibility,
                        policy.redaction_policy_ref.clone().unwrap_or_default(),
                    )
                })
                .collect::<Vec<_>>();
            frame.render_widget(
                Paragraph::new(lines.join("\n"))
                    .block(Block::default().title("External Source Trust").borders(Borders::ALL))
                    .wrap(Wrap { trim: false }),
                frame.area(),
            )
        })
        .expect("draw external source trust");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_channel_status_for_test(channels: &[ChannelSnapshot]) -> String {
    render_channel_status_with_feishu_check_for_test(channels, None)
}

pub fn render_channel_status_with_feishu_check_for_test(
    channels: &[ChannelSnapshot],
    latest_feishu_check: Option<&FeishuCheckSnapshot>,
) -> String {
    let backend = TestBackend::new(240, 12);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let mut lines = channels
        .iter()
        .map(|channel| {
            format!(
                "{} | {} | {} | {} | {}",
                channel.adapter_id,
                channel.kind,
                channel.state,
                channel.risk_class,
                channel.capabilities.join(",")
            )
        })
        .collect::<Vec<_>>();
    if let Some(check) = latest_feishu_check {
        lines.push(format!(
            "feishu.check {} | readiness={} | latest_reason={} | transport={} | trust={} | network={} | redaction={}",
            check.adapter_id,
            check.state,
            check.reason_code,
            check.transport,
            check.trust_posture,
            check.network_egress_posture,
            check.redaction_marker,
        ));
    }
    let body = lines.join("\n");

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(body)
                    .block(Block::default().title("Channels").borders(Borders::ALL)),
                frame.area(),
            )
        })
        .expect("draw channel status");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_feishu_check_for_test(snapshot: &FeishuCheckSnapshot) -> String {
    let backend = TestBackend::new(400, 14);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let message = snapshot.message.clone().unwrap_or_default();
    let body = format!(
        concat!(
            "adapter={} | state={} | reason={} | transport={} | endpoint={} | ",
            "credentials={} | trust={} | network={} | redaction={} | checked_at={} | message={}"
        ),
        snapshot.adapter_id,
        snapshot.state,
        snapshot.reason_code,
        snapshot.transport,
        snapshot.endpoint_host_summary,
        snapshot.credential_ref_summary.join(","),
        snapshot.trust_posture,
        snapshot.network_egress_posture,
        snapshot.redaction_marker,
        snapshot.checked_at,
        message,
    );

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(body).block(
                    Block::default()
                        .title("Feishu transport check")
                        .borders(Borders::ALL),
                ),
                frame.area(),
            )
        })
        .expect("draw feishu transport check");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_channel_ingress_diagnostics_for_test(
    diagnostics: &[ChannelIngressDiagnosticSnapshot],
) -> String {
    let backend = TestBackend::new(160, 18);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let body = diagnostics
        .iter()
        .map(|diagnostic| {
            format!(
                "{} | {} | {} | {} | dup={} | attach={} | hash={}",
                diagnostic.external_message_id,
                diagnostic.external_thread_id,
                diagnostic.external_user_id,
                diagnostic.binding_state,
                diagnostic.duplicate_reason,
                diagnostic.attachment_skipped_reason,
                diagnostic.payload_hash,
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(body).block(
                    Block::default()
                        .title("Channel diagnostics")
                        .borders(Borders::ALL),
                ),
                frame.area(),
            )
        })
        .expect("draw channel diagnostics");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_channel_review_dashboard_for_test(
    bindings: &ChannelBindingsSnapshot,
    decisions: &[ChannelBindingDecisionSnapshot],
    diagnostics: &[ChannelIngressDiagnosticSnapshot],
) -> String {
    let backend = TestBackend::new(180, 24);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let identity_lines = bindings
        .identity_bindings
        .iter()
        .map(|binding| {
            format!(
                "identity {} | {} | {} | {}",
                binding.identity_binding_id,
                binding.adapter_id,
                binding.external_user_id,
                binding.state
            )
        })
        .collect::<Vec<_>>();
    let thread_lines = bindings
        .thread_bindings
        .iter()
        .map(|binding| {
            format!(
                "thread {} | {} | {} | {} | {}",
                binding.thread_binding_id,
                binding.adapter_id,
                binding.external_thread_id,
                binding.session_id,
                binding.state
            )
        })
        .collect::<Vec<_>>();
    let decision_lines = decisions
        .iter()
        .map(|decision| {
            format!(
                "decision {} | {} | {} | {} | {}",
                decision.binding_decision_id,
                decision.adapter_id,
                decision.external_user_id,
                decision.external_thread_id,
                decision.decision_kind
            )
        })
        .collect::<Vec<_>>();
    let diagnostic_lines = diagnostics
        .iter()
        .map(|diagnostic| {
            format!(
                "diagnostic {} | {} | {} | {} | {}",
                diagnostic.ingress_diagnostic_id,
                diagnostic.adapter_id,
                diagnostic.external_message_id,
                diagnostic.binding_state,
                diagnostic.payload_hash
            )
        })
        .collect::<Vec<_>>();
    let body = [
        identity_lines,
        thread_lines,
        decision_lines,
        diagnostic_lines,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(body).block(
                    Block::default()
                        .title("Channel review")
                        .borders(Borders::ALL),
                ),
                frame.area(),
            )
        })
        .expect("draw channel review");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_channel_delivery_attempts_for_test(
    attempts: &[ChannelDeliveryAttemptSnapshot],
) -> String {
    let backend = TestBackend::new(180, 18);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let body = attempts
        .iter()
        .map(|attempt| {
            format!(
                "{} | {} | {}/{} | next={} | error={} | terminal={} | hash={}",
                attempt.delivery_attempt_id,
                attempt.state,
                attempt.retry_count,
                attempt.max_attempts,
                attempt.next_attempt_at,
                attempt.last_error,
                attempt.terminal_reason,
                attempt.adapter_payload_hash,
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(body).block(
                    Block::default()
                        .title("Channel delivery")
                        .borders(Borders::ALL),
                ),
                frame.area(),
            )
        })
        .expect("draw channel delivery diagnostics");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn format_channel_delivery_worker_status_summary(
    status: &ChannelDeliveryWorkerStatusSnapshot,
) -> String {
    format!(
        concat!(
            "channel_delivery_worker enabled={} lease_name={} lease_acquired={}\n",
            "holder={} held_by_current_process={} contention_state={} backoff_reason={}\n",
            "heartbeat_at={} expires_at={}\n",
            "last_tick_started_at={} last_tick_finished_at={}\n",
            "last_tick={}"
        ),
        status.enabled,
        status.lease_name,
        status.lease_acquired,
        status.holder_summary,
        status.held_by_current_process,
        status.contention_state,
        status.backoff_reason,
        status.heartbeat_at,
        status.expires_at,
        status.last_tick_started_at,
        status.last_tick_finished_at,
        status.last_tick_result_summary,
    )
}

pub fn render_channel_transport_pilot_for_test(
    snapshot: &ChannelTransportPilotSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let body = format!(
        concat!(
            "{} | {} | next={} | polled={} | accepted={} | ",
            "review_needed={} | duplicate={} | degraded={} | {}"
        ),
        snapshot.adapter_id,
        snapshot.status,
        snapshot.next_cursor,
        snapshot.polled_messages,
        snapshot.accepted_messages,
        snapshot.review_needed,
        snapshot.duplicate_messages,
        snapshot.degraded_reason,
        snapshot.details,
    );

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(body).block(
                    Block::default()
                        .title("Channel transport")
                        .borders(Borders::ALL),
                ),
                frame.area(),
            )
        })
        .expect("draw channel transport pilot");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_autonomy_status_for_test(
    level: &str,
    scopes: &[DelegationScopeSnapshot],
    audits: &[AutonomyAuditEventSnapshot],
) -> String {
    let backend = TestBackend::new(150, 18);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let scope_lines = scopes
        .iter()
        .map(|scope| {
            format!(
                "{} | {} | {} | {} | actions={} | tools={} | channels={} | grant={} | revoke={}",
                scope.delegation_scope_id,
                scope.workspace_id,
                scope.goal_id,
                scope.state,
                scope.allowed_actions.join(","),
                scope.allowed_tools.join(","),
                scope.allowed_channels.join(","),
                scope.grant_reason,
                scope.revoke_reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let audit_lines = audits
        .iter()
        .map(|event| {
            format!(
                "{} | {} | {} | {} | {} | {} | {} | {}",
                event.autonomy_audit_event_id,
                event.workspace_id,
                event.event_kind,
                event.delegation_scope_id,
                event.decision_kind,
                event.action_kind,
                event.reason,
                event.evidence
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    terminal
        .draw(|frame| {
            let areas = Layout::vertical([
                Constraint::Length(4),
                Constraint::Length(7),
                Constraint::Min(5),
            ])
            .split(frame.area());
            frame.render_widget(
                Paragraph::new(format!("level: {level}"))
                    .block(Block::default().title("Autonomy").borders(Borders::ALL)),
                areas[0],
            );
            frame.render_widget(
                Paragraph::new(scope_lines).block(
                    Block::default()
                        .title("Delegation Scopes")
                        .borders(Borders::ALL),
                ),
                areas[1],
            );
            frame.render_widget(
                Paragraph::new(audit_lines).block(
                    Block::default()
                        .title("Autonomy Audit")
                        .borders(Borders::ALL),
                ),
                areas[2],
            );
        })
        .expect("draw autonomy status");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_stewardship_status_for_test(
    goals: &[StewardshipGoalSnapshot],
    follow_ups: &[FollowUpTaskSnapshot],
    triggers: &[WatchTriggerSnapshot],
) -> String {
    let backend = TestBackend::new(160, 20);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let goal_lines = goals
        .iter()
        .map(|goal| {
            format!(
                "{} | {} | {} | {}",
                goal.goal_id, goal.state, goal.title, goal.stewardship_scope
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let follow_up_lines = follow_ups
        .iter()
        .map(|follow_up| {
            format!(
                "{} | {} | {} | {} | {}",
                follow_up.follow_up_task_id,
                follow_up.goal_id,
                follow_up.state,
                follow_up.action_summary,
                follow_up.ready_reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let trigger_lines = triggers
        .iter()
        .map(|trigger| {
            format!(
                "{} | {} | {} | {} | {} | next_due={} | gate={} | runs={} failures={} | {}",
                trigger.watch_trigger_id,
                trigger.kind,
                trigger.state,
                trigger.recurrence_summary,
                trigger.fire_reason,
                trigger.next_due_at,
                trigger.scheduler_gate_policy,
                trigger.run_count,
                trigger.failure_count,
                trigger.cancel_reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    terminal
        .draw(|frame| {
            let areas = Layout::vertical([
                Constraint::Length(7),
                Constraint::Length(6),
                Constraint::Min(5),
            ])
            .split(frame.area());
            frame.render_widget(
                Paragraph::new(goal_lines).block(
                    Block::default()
                        .title("Stewardship Goals")
                        .borders(Borders::ALL),
                ),
                areas[0],
            );
            frame.render_widget(
                Paragraph::new(follow_up_lines)
                    .block(Block::default().title("Follow-Ups").borders(Borders::ALL)),
                areas[1],
            );
            frame.render_widget(
                Paragraph::new(trigger_lines).block(
                    Block::default()
                        .title("Watch Triggers")
                        .borders(Borders::ALL),
                ),
                areas[2],
            );
        })
        .expect("draw stewardship status");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn render_memory_evidence_for_test(
    chunks: &[MemoryEvidenceSnapshot],
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let lines = chunks
        .iter()
        .map(|chunk| {
            format!(
                "{} | {} | {} | {} | {}",
                chunk.chunk_id,
                chunk.lifecycle_state,
                chunk.review_state,
                chunk.provenance.source_kind,
                chunk.normalized_content
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    terminal
        .draw(|frame| {
            frame.render_widget(
                Paragraph::new(lines)
                    .block(
                        Block::default()
                            .title("Memory Evidence")
                            .borders(Borders::ALL),
                    )
                    .wrap(Wrap { trim: true }),
                frame.area(),
            );
        })
        .expect("draw memory evidence");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

fn format_latest_tool_outcome(snapshot: &SessionDiagnosticsSnapshot) -> String {
    if snapshot.latest_tool_name.is_empty() && snapshot.latest_tool_outcome.is_empty() {
        return String::new();
    }
    format!(
        "{} {} contract={} not_executed={} {}",
        snapshot.latest_tool_name,
        snapshot.latest_tool_outcome,
        snapshot.latest_tool_contract_kind,
        snapshot.latest_tool_not_executed,
        snapshot.latest_tool_message
    )
}

fn format_memory_operator_diagnostics(snapshot: &SessionDiagnosticsSnapshot) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(deposition) = &snapshot.memory_deposition {
        let run = match (
            deposition.latest_run_trigger.as_deref(),
            deposition.latest_run_source_sequence_start,
            deposition.latest_run_source_sequence_end,
        ) {
            (Some(trigger), Some(start), Some(end)) => {
                format!(" run={trigger} source={start}..{end}")
            }
            (Some(trigger), _, _) => format!(" run={trigger}"),
            _ => String::new(),
        };
        lines.push(format!(
            "memory_deposition: enabled={} archivist={} trigger={}{}",
            deposition.policy_enabled, deposition.archivist_mode, deposition.archivist_trigger, run
        ));
        lines.push(format!(
            "deposition_counts: proposed={} skipped={} accepted={} degraded={} duplicate={}",
            deposition.proposed_count,
            deposition.skipped_count,
            deposition.accepted_count,
            deposition.degraded_count,
            deposition.duplicate_count
        ));
        if let (Some(kind), Some(state)) = (
            deposition.latest_candidate_kind.as_deref(),
            deposition.latest_candidate_state.as_deref(),
        ) {
            let reason = deposition
                .latest_skip_reason
                .as_deref()
                .or(deposition.latest_degraded_reason.as_deref())
                .unwrap_or("");
            let confidence = deposition.latest_confidence_label.as_deref().unwrap_or("");
            lines.push(format!(
                "deposition_candidate: candidate={kind}/{state} reason={reason} confidence={confidence}"
            ));
        }
        lines.push(format!(
            "deposition_writes: accepted_writes={} sanitization={}",
            deposition.accepted_write_count, deposition.accepted_write_sanitization_posture
        ));
        lines.push(format!(
            "deposition_note: {}",
            deposition.confidence_vs_recall_score_note
        ));
        lines.push(format!(
            "deposition_preset: preset={} threshold_opt_in={} threshold_turns={} threshold_tools={} threshold_pressure_bp={} latest_threshold_outcome={}",
            deposition.archivist_preset,
            deposition.threshold_opt_in_effective,
            deposition.threshold_turn_count,
            deposition.threshold_tool_call_count,
            deposition.threshold_context_pressure_basis_points,
            deposition.latest_threshold_outcome.as_deref().unwrap_or("none"),
        ));
        if let Some(hygiene) = &deposition.hygiene {
            lines.push(format!(
                "deposition_hygiene: runs={} candidates={} duplicates={} zero_accepted_streak={} hints={}",
                hygiene.observed_run_count,
                hygiene.observed_candidate_count,
                hygiene.duplicate_count,
                hygiene.zero_accepted_run_streak,
                hygiene.misconfiguration_hints.join(",")
            ));
        }
    }
    if let Some(recall) = &snapshot.memory_recall_tool {
        lines.push(format!(
            "memory_recall_tool: recall_tool={}/{} citations={} chars={}",
            recall.state, recall.reason, recall.citation_count, recall.rendered_chars
        ));
    }
    if let Some(adapter) = snapshot.memory_recall_adapter_path.as_deref() {
        lines.push(format!(
            "recall_quality: adapter={} candidates={} scored={} post_min_score={} selected={} zero_match={} degraded={}",
            adapter,
            snapshot.memory_recall_candidate_count.unwrap_or_default(),
            snapshot.memory_recall_scored_count.unwrap_or_default(),
            snapshot.memory_recall_post_min_score_count.unwrap_or_default(),
            snapshot.memory_recall_selected_count.unwrap_or_default(),
            snapshot.memory_recall_zero_match_bucket.as_deref().unwrap_or("none"),
            snapshot.memory_recall_degraded_reason.as_deref().unwrap_or("none"),
        ));
    }
    if let Some(breakdown) = snapshot.memory_recall_top_result_breakdown.as_deref() {
        lines.push(format!("recall_top_breakdown: {breakdown}"));
    }
    if let Some(state) = snapshot.tool_rule_projection_state.as_deref() {
        lines.push(format!(
            "tool_rule_projection: state={} count={} rendered_chars={} truncated={} note={}",
            state,
            snapshot.tool_rule_projection_count.unwrap_or_default(),
            snapshot
                .tool_rule_projection_rendered_chars
                .unwrap_or_default(),
            snapshot.tool_rule_projection_truncated.unwrap_or(false),
            snapshot.tool_rule_projection_note.as_deref().unwrap_or(""),
        ));
    }
    lines
}

fn format_compression_retry_surface(snapshot: &SessionDiagnosticsSnapshot) -> String {
    let mut parts = Vec::new();
    if let Some(layer) = snapshot.latest_checkpoint_layer.as_deref() {
        parts.push(format!("checkpoint={layer}"));
    }
    if let (Some(start), Some(end)) = (
        snapshot.latest_checkpoint_source_sequence_start,
        snapshot.latest_checkpoint_source_sequence_end,
    ) {
        parts.push(format!("source={start}..{end}"));
    }
    if let Some(gap) = snapshot.latest_checkpoint_gap {
        parts.push(format!("gap={gap}"));
    }
    if let Some(state) = snapshot.latest_retry_state.as_deref() {
        parts.push(format!("retry={state}"));
    }
    if let Some(mode) = snapshot.llm_compaction_active_mode.as_deref() {
        parts.push(format!("llm_mode={mode}"));
    }
    if let Some(state) = snapshot.llm_compaction_breaker_state.as_deref() {
        parts.push(format!("breaker={state}"));
    }
    if let Some(state) = snapshot.latest_llm_compaction_attempt_state.as_deref() {
        let layer = snapshot
            .latest_llm_compaction_attempt_layer
            .as_deref()
            .unwrap_or("-");
        parts.push(format!("llm_attempt={state}:{layer}"));
    }
    if let Some(reason) = snapshot.latest_llm_compaction_fallback_reason.as_deref() {
        parts.push(format!("fallback={reason}"));
    }
    parts.join(" ")
}

fn format_tool_diagnostics(snapshot: &SessionDiagnosticsSnapshot) -> String {
    let mut lines = Vec::new();
    if let Some(tool_diagnostics) = &snapshot.tool_diagnostics {
        let mcp_summary = tool_diagnostics.mcp_runtime.as_ref().map(|mcp| {
            format!(
                " | mcp: servers={} active={} degraded={} conflicts={}",
                mcp.configured_server_count,
                mcp.active_connection_count,
                mcp.degraded_connection_count,
                mcp.conflict_count
            )
        });
        lines.push(
            format!(
                "registered={} visible={} conflicts={}",
                tool_diagnostics.registered_tool_count,
                tool_diagnostics.visible_tool_count,
                tool_diagnostics.conflict_count
            ) + mcp_summary.as_deref().unwrap_or(""),
        );
        if let Some(mcp) = &tool_diagnostics.mcp_runtime {
            let latest_check_count = mcp
                .servers
                .iter()
                .filter(|server| !server.latest_check_reason_code.is_empty())
                .count();
            if latest_check_count > 0 {
                lines.push(format!(
                    "mcp.operator: servers={} latest_checks={}",
                    mcp.configured_server_count, latest_check_count
                ));
            }
            lines.extend(mcp.servers.iter().map(|server| {
                format!(
                    "mcp.server {} transport={} endpoint={} network={} tls={} state={} catalog={} trust={} read_only={} tools={} resources={} reason={} latest_check={} runtime={} check_message={} checked_at={}",
                    server.server_id,
                    non_empty_value(&server.transport, "unknown"),
                    non_empty_value(&server.endpoint_summary, "none"),
                    non_empty_value(&server.network_egress_posture, "unknown"),
                    non_empty_value(&server.tls_policy, "unknown"),
                    server.connection_state,
                    server.catalog_state,
                    if server.trust_state.is_empty() {
                        "unknown"
                    } else {
                        &server.trust_state
                    },
                    server.read_only,
                    server.tool_count,
                    server.resource_count,
                    if server.reason_code.is_empty() {
                        "none"
                    } else {
                        &server.reason_code
                    },
                    if server.latest_check_reason_code.is_empty() {
                        "none"
                    } else {
                        &server.latest_check_reason_code
                    },
                    format_runtime_summary(
                        &server.latest_runtime_kind,
                        &server.latest_runtime_source,
                        &server.latest_runtime_state,
                        &server.latest_runtime_version,
                        &server.latest_runtime_path_label,
                        &server.latest_runtime_reason_code,
                    ),
                    if server.latest_check_message.is_empty() {
                        "none"
                    } else {
                        &server.latest_check_message
                    },
                    if server.latest_check_checked_at.is_empty() {
                        "none"
                    } else {
                        &server.latest_check_checked_at
                    }
                )
            }));
        }
        lines.extend(tool_diagnostics.tools.iter().map(|tool| {
            format!(
                "{} permission={} toolset={} visibility={}",
                tool.name, tool.permission_level, tool.toolset, tool.visibility_reason_code
            )
        }));
        if !tool_diagnostics.executable_sources.is_empty() {
            let recoverable_count = tool_diagnostics
                .executable_sources
                .iter()
                .filter(|source| source.recoverable)
                .count();
            lines.push("Executable sources:".to_owned());
            lines.push(format!(
                "executable.lifecycle: sources={} recoverable={}",
                tool_diagnostics.executable_sources.len(),
                recoverable_count
            ));
            lines.extend(tool_diagnostics.executable_sources.iter().map(|source| {
                format!(
                    "{} {} state={} lifecycle={} recoverable={} rollback={} latest_lifecycle={} tools={} trust={} sandbox={} env_names={} config_keys={} next_action={} conflicts={} owners={} runtime={}",
                    source.source_id,
                    source.source_kind,
                    source.state,
                    if source.lifecycle_state.is_empty() {
                        "none"
                    } else {
                        &source.lifecycle_state
                    },
                    source.recoverable,
                    if source.rollback_posture.is_empty() {
                        "none"
                    } else {
                        &source.rollback_posture
                    },
                    if source.latest_lifecycle_reason_code.is_empty() {
                        "none"
                    } else {
                        &source.latest_lifecycle_reason_code
                    },
                    source.normalized_tool_names.join(","),
                    source.trust_policy_ref.as_deref().unwrap_or("none"),
                    source.required_sandbox_capabilities.join(","),
                    source.required_env_names.join(","),
                    source.required_config_keys.join(","),
                    source.next_action.as_deref().unwrap_or("none"),
                    source.conflict_tool_names.join(","),
                    source.conflict_source_names.join(","),
                    format_runtime_summary(
                        &source.latest_runtime_kind,
                        &source.latest_runtime_source,
                        &source.latest_runtime_state,
                        &source.latest_runtime_version,
                        &source.latest_runtime_path_label,
                        &source.latest_runtime_reason_code,
                    )
                )
            }));
        }
        if let Some(mcp) = &tool_diagnostics.mcp_runtime {
            if let Some(read) = &mcp.latest_resource_read {
                lines.push(format!(
                    "mcp.latest_resource_read {} transport={} outcome={} original={} returned={} truncated={} reason={} truncation={}",
                    read.server_id,
                    non_empty_value(&read.transport, "unknown"),
                    read.outcome,
                    read.original_bytes,
                    read.returned_bytes,
                    read.truncated,
                    read.reason_code,
                    if read.truncation_reason_code.is_empty() {
                        "none"
                    } else {
                        &read.truncation_reason_code
                    }
                ));
            }
            if let Some(invoke) = &mcp.latest_tool_invoke {
                lines.push(format!(
                    "mcp.latest_tool_invoke {} transport={} raw={} outcome={} original={} returned={} truncated={} reason={} truncation={}",
                    invoke.normalized_tool_name,
                    non_empty_value(&invoke.transport, "unknown"),
                    invoke.raw_tool_name,
                    invoke.outcome,
                    invoke.original_bytes,
                    invoke.returned_bytes,
                    invoke.truncated,
                    invoke.reason_code,
                    if invoke.truncation_reason_code.is_empty() {
                        "none"
                    } else {
                        &invoke.truncation_reason_code
                    }
                ));
            }
        }
        if !tool_diagnostics.toolsets.is_empty() {
            lines.push(format!(
                "toolsets: {}",
                tool_diagnostics.toolsets.join(", ")
            ));
        }
    }
    if let Some(ecosystem) = &snapshot.local_ecosystem {
        lines.push(format!(
            "ecosystem: sources={} visible={} hidden={} invalid={} trust_blocked={} degraded={} conflicted={} side_effects={}",
            ecosystem.source_count,
            ecosystem.visible_tool_count,
            ecosystem.hidden_tool_count,
            ecosystem.invalid_count,
            ecosystem.trust_blocked_count,
            ecosystem.degraded_count,
            ecosystem.conflicted_count,
            ecosystem.side_effects
        ));
        lines.extend(ecosystem.sources.iter().map(|source| {
            format!(
                "ecosystem.source {} kind={} state={} reason={} lifecycle={} recoverable={} rollback={} next_action={}",
                source.source_id,
                source.source_kind,
                source.state,
                source.reason_code,
                if source.lifecycle_state.is_empty() {
                    "none"
                } else {
                    &source.lifecycle_state
                },
                source.recoverable,
                if source.rollback_posture.is_empty() {
                    "none"
                } else {
                    &source.rollback_posture
                },
                if source.next_actions.is_empty() {
                    "none".to_owned()
                } else {
                    source.next_actions.join(",")
                }
            )
        }));
    }
    lines.join("\n")
}

fn format_runtime_summary(
    runtime_kind: &str,
    runtime_source: &str,
    runtime_state: &str,
    runtime_version: &str,
    runtime_path_label: &str,
    runtime_reason_code: &str,
) -> String {
    if runtime_kind.is_empty()
        && runtime_source.is_empty()
        && runtime_state.is_empty()
        && runtime_version.is_empty()
        && runtime_path_label.is_empty()
        && runtime_reason_code.is_empty()
    {
        return "none".to_owned();
    }
    format!(
        "kind:{} source:{} state:{} version:{} path_label:{} reason:{}",
        non_empty_value(runtime_kind, "none"),
        non_empty_value(runtime_source, "none"),
        non_empty_value(runtime_state, "none"),
        non_empty_value(runtime_version, "none"),
        non_empty_value(runtime_path_label, "none"),
        non_empty_value(runtime_reason_code, "none")
    )
}

pub fn render_tool_diagnostics_for_test(snapshot: &SessionDiagnosticsSnapshot) -> String {
    format_tool_diagnostics(snapshot)
}

fn format_learning_diagnostics(snapshot: &SessionDiagnosticsSnapshot) -> String {
    match (
        snapshot.learning_intent_count,
        snapshot.pending_learning_intent_count,
        snapshot.latest_learning_intent_kind.as_deref(),
        snapshot.latest_learning_intent_state.as_deref(),
        snapshot.latest_learning_route_target.as_deref(),
        snapshot.learning_degraded_reason.as_deref(),
    ) {
        (Some(total), pending, Some(kind), Some(state), Some(target), degraded) => format!(
            "total={total} pending={} latest={kind}/{state} route_target={target} degraded={}",
            pending.unwrap_or(0),
            degraded.unwrap_or("")
        ),
        (Some(total), pending, Some(kind), Some(state), None, degraded) => format!(
            "total={total} pending={} latest={kind}/{state} degraded={}",
            pending.unwrap_or(0),
            degraded.unwrap_or("")
        ),
        (Some(total), pending, _, _, _, _) => {
            format!("total={total} pending={}", pending.unwrap_or(0))
        }
        _ => String::new(),
    }
}

fn format_channel_prompt_evidence_summary(snapshot: &ChannelPromptEvidenceSnapshot) -> String {
    format!(
        "{} {} {} {} {} {}",
        snapshot.adapter_id,
        snapshot.external_message_id,
        snapshot.external_thread_id,
        snapshot.binding_state,
        snapshot.attachment_skipped_reason,
        snapshot.delivery_target
    )
}

fn format_draft_follow_up_resume_summary(snapshot: &DraftFollowUpResumeSnapshot) -> String {
    format!(
        "{} {} {} {} {} {}",
        snapshot.status,
        snapshot.draft_task_id,
        snapshot.follow_up_task_id,
        snapshot.channel_adapter_id,
        snapshot.external_thread_id,
        snapshot.trigger_evidence
    )
}

fn format_explainability_summary(
    latest_failure_chain: Option<&str>,
    latest_stuck_reason: Option<&str>,
    latest_recovery_path: Option<&str>,
    latest_replay_rebuild_source: Option<&str>,
) -> String {
    [
        latest_failure_chain,
        latest_stuck_reason,
        latest_recovery_path,
        latest_replay_rebuild_source,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" | ")
}

fn format_explainability_lines(
    latest_failure_chain: Option<&str>,
    latest_stuck_reason: Option<&str>,
    latest_recovery_path: Option<&str>,
    latest_replay_rebuild_source: Option<&str>,
) -> String {
    [
        latest_failure_chain,
        latest_stuck_reason,
        latest_recovery_path,
        latest_replay_rebuild_source,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n")
}

fn non_empty_str(value: &str) -> Option<&str> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn non_empty_value<'a>(value: &'a str, fallback: &'static str) -> &'a str {
    if value.is_empty() {
        fallback
    } else {
        value
    }
}

fn format_provider_error(
    category: Option<&str>,
    provider: Option<&str>,
    model: Option<&str>,
    message: Option<&str>,
    note: Option<&str>,
) -> String {
    match (category, provider, model, message, note) {
        (Some(category), Some(provider), Some(model), Some(message), Some(note)) => {
            format!("{category} {provider}/{model} {message} | {note}")
        }
        (Some(category), _, _, Some(message), _) => format!("{category} {message}"),
        (Some(category), _, _, None, _) => category.to_owned(),
        _ => String::new(),
    }
}

fn format_streaming_evidence(snapshot: &SessionDiagnosticsSnapshot) -> String {
    format!(
        "thinking_count={} thinking={} usage={} cost={}",
        snapshot.latest_thinking_delta_count.unwrap_or_default(),
        snapshot
            .latest_thinking_event_summary
            .as_deref()
            .unwrap_or(""),
        snapshot
            .latest_provider_usage_summary
            .as_deref()
            .unwrap_or(""),
        snapshot
            .latest_provider_cost_summary
            .as_deref()
            .unwrap_or("")
    )
}

fn format_profile_context(state: Option<&str>, count: Option<u32>) -> String {
    match (state, count) {
        (Some(state), Some(count)) => format!("{state} {count}"),
        (Some(state), None) => state.to_owned(),
        _ => String::new(),
    }
}

fn format_memory_signal(
    recall_state: Option<&str>,
    recall_count: Option<u32>,
    write_state: Option<&str>,
    recall_summary: Option<&str>,
    citations: &[MemoryRecallCitationSnapshot],
) -> String {
    let mut parts = Vec::new();
    match (recall_state, recall_count) {
        (Some(recall), Some(count)) => parts.push(format!("recall {recall} {count}")),
        (Some(recall), None) => parts.push(format!("recall {recall}")),
        _ => {}
    }
    if let Some(summary) = recall_summary.filter(|summary| !summary.is_empty()) {
        parts.push(format!("recall_summary {summary}"));
    }
    if let Some(citation) = citations.first() {
        let terms = if citation.matched_terms.is_empty() {
            "none".to_owned()
        } else {
            citation.matched_terms.join("|")
        };
        parts.push(format!(
            "citation {} scope={} score={} reason={} terms={}",
            citation.memory_id, citation.scope, citation.score, citation.reason, terms
        ));
    }
    if let Some(write) = write_state {
        parts.push(format!("write {write}"));
    }
    parts.join(" | ")
}

fn approval_target(approval: &ApprovalRequestSnapshot) -> String {
    approval
        .command
        .clone()
        .or_else(|| approval.path.clone())
        .unwrap_or_else(|| approval.requested_action.clone())
}

fn format_approval_safety_summary(approval: &ApprovalRequestSnapshot) -> String {
    let mut parts = Vec::new();
    parts.push(format!("action={}", approval.requested_action));
    parts.push(format!(
        "remembered={}",
        if approval.remembered_decision_state.is_empty() {
            "NONE"
        } else {
            approval.remembered_decision_state.as_str()
        }
    ));
    parts.push(format!("target={}", approval_target(approval)));
    if let Some(workspace_root) = approval.workspace_root.as_deref() {
        parts.push(format!("workspace={workspace_root}"));
    }
    if !approval.sandbox_profile_name.is_empty() {
        parts.push(format!("sandbox={}", approval.sandbox_profile_name));
    }
    if approval.estimated_tool_units > 0 {
        parts.push(format!("tool_units={}", approval.estimated_tool_units));
    }
    if !approval.risk_reason.is_empty() {
        parts.push(format!("risk={}", approval.risk_reason));
    }
    parts.join(" | ")
}

fn format_approval_safety_line1(approval: &ApprovalRequestSnapshot) -> String {
    format!(
        "action={} | remembered={} | target={}",
        approval.requested_action,
        if approval.remembered_decision_state.is_empty() {
            "NONE"
        } else {
            approval.remembered_decision_state.as_str()
        },
        approval_target(approval)
    )
}

fn format_approval_safety_line2(approval: &ApprovalRequestSnapshot) -> String {
    let mut parts = Vec::new();
    if let Some(workspace_root) = approval.workspace_root.as_deref() {
        parts.push(format!("workspace={workspace_root}"));
    }
    if !approval.sandbox_profile_name.is_empty() {
        parts.push(format!("sandbox={}", approval.sandbox_profile_name));
    }
    if approval.estimated_tool_units > 0 {
        parts.push(format!("tool_units={}", approval.estimated_tool_units));
    }
    parts.join(" | ")
}

fn format_approval_safety_line3(approval: &ApprovalRequestSnapshot) -> String {
    if approval.risk_reason.is_empty() {
        String::new()
    } else {
        format!("risk={}", approval.risk_reason)
    }
}

fn format_interactive_approval_safety_summary(state: &InteractiveChatState) -> String {
    let mut parts = Vec::new();
    if let Some(target) = state.latest_approval_target.as_deref() {
        parts.push(format!("target={target}"));
    }
    if let Some(workspace_root) = state.latest_approval_workspace_root.as_deref() {
        parts.push(format!("workspace={workspace_root}"));
    }
    if let Some(sandbox) = state.latest_approval_sandbox_profile.as_deref() {
        parts.push(format!("sandbox={sandbox}"));
    }
    if state.latest_approval_estimated_tool_units > 0 {
        parts.push(format!(
            "tool_units={}",
            state.latest_approval_estimated_tool_units
        ));
    }
    if let Some(risk) = state.latest_approval_risk_reason.as_deref() {
        parts.push(format!("risk={risk}"));
    }
    if let Some(remembered) = state.latest_approval_remembered_state.as_deref() {
        parts.push(format!("remembered={remembered}"));
    }
    parts.join(" | ")
}

pub fn render_interactive_chat_to_string(
    state: &InteractiveChatState,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_interactive_chat(frame, state))
        .expect("draw interactive chat");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

fn parse_memory_signal(note: &str) -> Option<String> {
    let recall = note
        .split_whitespace()
        .find_map(|part| part.strip_prefix("memory_recall="))
        .map(str::to_owned);
    let count = note
        .split_whitespace()
        .find_map(|part| part.strip_prefix("memory="))
        .map(str::to_owned);
    let write = note
        .split_whitespace()
        .find_map(|part| part.strip_prefix("memory_write="))
        .map(str::to_owned);
    match (recall, count, write) {
        (Some(recall), Some(count), Some(write)) => {
            Some(format!("recall {recall} {count} | write {write}"))
        }
        (Some(recall), Some(count), None) => Some(format!("recall {recall} {count}")),
        (Some(recall), None, Some(write)) => Some(format!("recall {recall} | write {write}")),
        (None, None, Some(write)) => Some(format!("write {write}")),
        _ => None,
    }
}

fn parse_recovery_signal(note: &str) -> Option<String> {
    let projection = note
        .split_whitespace()
        .find_map(|part| part.strip_prefix("projection="))
        .map(|value| value.to_ascii_uppercase());
    match projection {
        Some(projection) => Some(projection),
        None => None,
    }
}

fn describe_pending_approval(value: &serde_json::Value) -> String {
    let mut projection_session =
        zen_agent_presentation::ProjectionSession::new("tui:approval-event");
    let document = zen_agent_presentation::project_approval_event(value, &mut projection_session);
    crate::presentation::pending_approval_description(&document)
        .unwrap_or_else(|_| "waiting for approval to proceed with approval required".to_owned())
}

fn safe_model_failure_message(category: &str) -> &'static str {
    match category {
        "timeout" => "请求超时",
        "rate_limited" => "请求过于频繁",
        "unavailable" => "模型服务暂时不可用",
        "authentication" => "模型认证失败",
        "invalid_request" => "模型请求无效",
        "content_filtered" => "内容未通过模型安全检查",
        "cancelled" => "请求已取消",
        _ => "模型服务暂时不可用",
    }
}

fn clear_pending_approval_lines(transcript_lines: &mut Vec<String>) {
    transcript_lines.retain(|line| !line.starts_with("assistant(pending approval): "));
}
