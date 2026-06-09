use zen_agent_domain::PromptGuardSourceKind;

use crate::app::core_types::PromptExecutionMode;

pub(crate) struct PromptExecutionWorkflow;

impl PromptExecutionWorkflow {
    pub(crate) fn prompt_guard_source_kind(
        has_channel_evidence: bool,
        prompt_mode: PromptExecutionMode,
    ) -> PromptGuardSourceKind {
        if has_channel_evidence {
            PromptGuardSourceKind::ChannelIngress
        } else if prompt_mode == PromptExecutionMode::DraftOnlyNoTools {
            PromptGuardSourceKind::ScheduledAutomationPrompt
        } else {
            PromptGuardSourceKind::UserPrompt
        }
    }
}
