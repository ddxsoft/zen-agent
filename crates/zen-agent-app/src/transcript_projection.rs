use anyhow::Result;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, RuntimeEventKind, RuntimeEventRecord, ToolCallCompletedPayload,
    TranscriptItem, TranscriptItemRole, UserPromptSubmittedPayload,
};

pub fn project_transcript(events: &[RuntimeEventRecord]) -> Result<Vec<TranscriptItem>> {
    let mut items = Vec::new();

    for event in events {
        match event.event_kind {
            RuntimeEventKind::SessionStarted => {}
            RuntimeEventKind::SessionInterrupted | RuntimeEventKind::SessionResumed => {}
            RuntimeEventKind::GatewayIngressReceived
            | RuntimeEventKind::ChannelPromptEvidenceRecorded
            | RuntimeEventKind::DraftFollowUpResumeCreated
            | RuntimeEventKind::DraftFollowUpResumeBlocked
            | RuntimeEventKind::DraftFollowUpResumeApprovalEscalated
            | RuntimeEventKind::PromptGuardVerdictRecorded
            | RuntimeEventKind::SkillContextAttached => {}
            RuntimeEventKind::PolicyDecisionRecorded
            | RuntimeEventKind::SandboxProfileSelected
            | RuntimeEventKind::ToolCallRequested
            | RuntimeEventKind::ToolCallStarted
            | RuntimeEventKind::BudgetCharged
            | RuntimeEventKind::ApprovalRequired
            | RuntimeEventKind::ApprovalResolved
            | RuntimeEventKind::ApprovalRememberedDecisionApplied
            | RuntimeEventKind::ApprovalRememberedDecisionRejected
            | RuntimeEventKind::BackgroundJobScheduled
            | RuntimeEventKind::BackgroundJobStarted
            | RuntimeEventKind::BackgroundJobCompleted
            | RuntimeEventKind::ModelCallStarted
            | RuntimeEventKind::ModelCallCompleted
            | RuntimeEventKind::AssistantDelta
            | RuntimeEventKind::TaskStateChanged
            | RuntimeEventKind::ContextSignalEmitted
            | RuntimeEventKind::ProviderErrorClassified => {}
            RuntimeEventKind::UserPromptSubmitted => {
                let payload: UserPromptSubmittedPayload =
                    serde_json::from_str(&event.payload_json)?;
                items.push(TranscriptItem {
                    sequence_no: event.sequence_no,
                    role: TranscriptItemRole::User,
                    text: payload.prompt_text,
                    source_event_type: event.event_kind.as_str().to_owned(),
                    recorded_at: event.recorded_at,
                });
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                let payload: AssistantTurnCompletedPayload =
                    serde_json::from_str(&event.payload_json)?;
                items.push(TranscriptItem {
                    sequence_no: event.sequence_no,
                    role: TranscriptItemRole::Assistant,
                    text: payload.assistant_text,
                    source_event_type: event.event_kind.as_str().to_owned(),
                    recorded_at: event.recorded_at,
                });
            }
            RuntimeEventKind::ToolCallCompleted => {
                let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json)?;
                let partial_summary = partial_tool_output_summary(&payload.output_json);
                let text = if payload.outcome != "SUCCEEDED" {
                    Some(payload.output_json)
                } else {
                    partial_summary
                };
                if let Some(text) = text {
                    items.push(TranscriptItem {
                        sequence_no: event.sequence_no,
                        role: TranscriptItemRole::Tool,
                        text,
                        source_event_type: event.event_kind.as_str().to_owned(),
                        recorded_at: event.recorded_at,
                    });
                }
            }
        }
    }

    Ok(items)
}

fn partial_tool_output_summary(output_json: &str) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(output_json).ok()?;
    let truncated = value
        .get("truncated")
        .and_then(|flag| flag.as_bool())
        .unwrap_or(false);
    let stdout_truncated = value
        .get("stdout_truncated")
        .and_then(|flag| flag.as_bool())
        .unwrap_or(false);
    let stderr_truncated = value
        .get("stderr_truncated")
        .and_then(|flag| flag.as_bool())
        .unwrap_or(false);

    (truncated || stdout_truncated || stderr_truncated).then(|| {
        serde_json::json!({
            "outcome": "SUCCEEDED",
            "contract_kind": "tool_succeeded",
            "truncated": truncated,
            "stdout_truncated": stdout_truncated,
            "stderr_truncated": stderr_truncated,
        })
        .to_string()
    })
}
