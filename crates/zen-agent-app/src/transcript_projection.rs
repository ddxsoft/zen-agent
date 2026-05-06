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
            RuntimeEventKind::GatewayIngressReceived | RuntimeEventKind::SkillContextAttached => {}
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
                if payload.outcome != "SUCCEEDED" {
                    items.push(TranscriptItem {
                        sequence_no: event.sequence_no,
                        role: TranscriptItemRole::Tool,
                        text: payload.output_json,
                        source_event_type: event.event_kind.as_str().to_owned(),
                        recorded_at: event.recorded_at,
                    });
                }
            }
        }
    }

    Ok(items)
}
