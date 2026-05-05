use crate::{memory_context::render_memory_context, skill_context::render_skill_context};
use anyhow::Result;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, MemoryRecord, ModelMessage, ModelMessageRole, RuntimeEventKind,
    RuntimeEventRecord, SkillContextBlock, UserPromptSubmittedPayload,
};

pub fn assemble_turn_messages(
    workspace_id: &str,
    memories: &[MemoryRecord],
    skill_blocks: &[SkillContextBlock],
    compressed_context: Option<&str>,
    replay_events: &[RuntimeEventRecord],
    new_prompt: &str,
) -> Result<Vec<ModelMessage>> {
    let mut system = format!("You are zen-agent operating in workspace `{workspace_id}`.");
    system.push_str(&render_memory_context(memories));
    system.push_str(&render_skill_context(skill_blocks));
    if let Some(block) = compressed_context {
        system.push_str("\n\n");
        system.push_str(block);
    }

    let mut messages = vec![ModelMessage {
        role: ModelMessageRole::System,
        content: system,
    }];

    for event in replay_events {
        match event.event_kind {
            RuntimeEventKind::SessionStarted => {}
            RuntimeEventKind::SessionInterrupted | RuntimeEventKind::SessionResumed => {}
            RuntimeEventKind::GatewayIngressReceived | RuntimeEventKind::SkillContextAttached => {}
            RuntimeEventKind::PolicyDecisionRecorded
            | RuntimeEventKind::SandboxProfileSelected
            | RuntimeEventKind::ToolCallRequested
            | RuntimeEventKind::ToolCallStarted
            | RuntimeEventKind::ToolCallCompleted
            | RuntimeEventKind::BudgetCharged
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
