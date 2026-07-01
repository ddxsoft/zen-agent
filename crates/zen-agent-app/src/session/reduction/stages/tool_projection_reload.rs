use zen_agent_domain::{ModelMessage, ReductionApplyMetadata};

pub(crate) struct ToolProjectionReloadStageResult {
    pub messages: Vec<ModelMessage>,
    pub apply_metadata: ReductionApplyMetadata,
}

pub(crate) fn run_tool_projection_reload_stage(
    messages: Vec<ModelMessage>,
) -> ToolProjectionReloadStageResult {
    let apply_metadata = ReductionApplyMetadata::no_apply(messages.len() as u32);

    ToolProjectionReloadStageResult {
        messages,
        apply_metadata,
    }
}
