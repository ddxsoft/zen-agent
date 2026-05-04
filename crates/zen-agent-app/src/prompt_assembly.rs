use anyhow::Result;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ModelMessage, ModelMessageRole, RuntimeEventKind,
    RuntimeEventRecord, UserPromptSubmittedPayload,
};

pub fn assemble_turn_messages(
    workspace_id: &str,
    prior_events: &[RuntimeEventRecord],
    new_prompt: &str,
) -> Result<Vec<ModelMessage>> {
    let mut messages = vec![ModelMessage {
        role: ModelMessageRole::System,
        content: format!("You are zen-agent operating in workspace `{workspace_id}`."),
    }];

    for event in prior_events {
        match event.event_kind {
            RuntimeEventKind::SessionStarted => {}
            RuntimeEventKind::SessionInterrupted | RuntimeEventKind::SessionResumed => {}
            RuntimeEventKind::ToolCallRequested
            | RuntimeEventKind::ToolCallStarted
            | RuntimeEventKind::ToolCallCompleted
            | RuntimeEventKind::ApprovalRequired
            | RuntimeEventKind::ApprovalResolved
            | RuntimeEventKind::BackgroundJobScheduled
            | RuntimeEventKind::BackgroundJobStarted
            | RuntimeEventKind::BackgroundJobCompleted => {}
            RuntimeEventKind::UserPromptSubmitted => {
                let payload: UserPromptSubmittedPayload =
                    serde_json::from_str(&event.payload_json)?;
                messages.push(ModelMessage {
                    role: ModelMessageRole::User,
                    content: payload.prompt_text,
                });
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                let payload: AssistantTurnCompletedPayload =
                    serde_json::from_str(&event.payload_json)?;
                messages.push(ModelMessage {
                    role: ModelMessageRole::Assistant,
                    content: payload.assistant_text,
                });
            }
        }
    }

    messages.push(ModelMessage {
        role: ModelMessageRole::User,
        content: new_prompt.to_owned(),
    });

    Ok(messages)
}
