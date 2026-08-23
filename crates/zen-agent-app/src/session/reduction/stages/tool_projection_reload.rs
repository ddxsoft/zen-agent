use std::collections::HashMap;

use zen_agent_domain::{
    ModelMessage, ReductionApplyMetadata, ReductionApplyMode, ReductionApplyTarget,
    ReductionOutcome, ReductionSkipReason, ReductionStageId,
};

use crate::session::reduction::stage::{StageControl, StageExecution};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolProjectionReloadProjection {
    pub tool_call_id: String,
    pub projected_content: String,
}

pub(crate) struct ToolProjectionReloadStageResult {
    pub messages: Vec<ModelMessage>,
    pub apply_metadata: ReductionApplyMetadata,
}

pub(crate) fn run_tool_projection_reload_stage(
    messages: Vec<ModelMessage>,
    projections: Vec<ToolProjectionReloadProjection>,
) -> ToolProjectionReloadStageResult {
    let before = crate::session::reduction::final_pressure_recheck(&messages);
    let projection_by_tool_call_id = projections
        .into_iter()
        .map(|projection| (projection.tool_call_id, projection.projected_content))
        .collect::<HashMap<_, _>>();
    let first_tool_call_id = messages
        .iter()
        .find_map(|message| message.tool_call_id.as_deref())
        .map(str::to_owned);

    let Some((tool_call_id, projected_content)) = messages.iter().find_map(|message| {
        let tool_call_id = message.tool_call_id.as_deref()?;
        projection_by_tool_call_id
            .get(tool_call_id)
            .map(|projected_content| (tool_call_id.to_owned(), projected_content.clone()))
    }) else {
        let mut apply_metadata = ReductionApplyMetadata::no_apply(before);
        apply_metadata.degraded_reason = first_tool_call_id
            .map(|_| zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_PROJECTION_MISSING.to_owned());
        return ToolProjectionReloadStageResult {
            messages,
            apply_metadata,
        };
    };

    let mut reloaded_messages = messages.clone();
    if let Some(target) = reloaded_messages
        .iter_mut()
        .find(|message| message.tool_call_id.as_deref() == Some(tool_call_id.as_str()))
    {
        target.content = projected_content;
    }
    let after = crate::session::reduction::final_pressure_recheck(&reloaded_messages);
    let apply_metadata = if after < before {
        ReductionApplyMetadata {
            effective_units_before: before,
            effective_units_after: after,
            apply_mode: ReductionApplyMode::ProjectionReload,
            applied_source_range: None,
            apply_target: Some(ReductionApplyTarget::ToolCallId(tool_call_id)),
            degraded_reason: None,
        }
    } else {
        ReductionApplyMetadata {
            effective_units_before: before,
            effective_units_after: before,
            apply_mode: ReductionApplyMode::NoApply,
            applied_source_range: None,
            apply_target: Some(ReductionApplyTarget::ToolCallId(tool_call_id)),
            degraded_reason: Some("apply_units_mismatch".to_owned()),
        }
    };
    let messages = if apply_metadata.apply_mode == ReductionApplyMode::ProjectionReload {
        reloaded_messages
    } else {
        messages
    };

    ToolProjectionReloadStageResult {
        messages,
        apply_metadata,
    }
}

pub(crate) fn adapt_tool_projection_reload_stage(
    messages: Vec<ModelMessage>,
    projections: Vec<ToolProjectionReloadProjection>,
) -> StageExecution {
    let result = run_tool_projection_reload_stage(messages, projections);
    let changed = result.apply_metadata.apply_mode == ReductionApplyMode::ProjectionReload;
    StageExecution {
        stage_id: ReductionStageId::ToolProjectionReload,
        control: if changed {
            StageControl::Continue { changed: true }
        } else {
            StageControl::Skip {
                reason: ReductionSkipReason::NoEligibleInput,
            }
        },
        messages: result.messages,
        apply_metadata: result.apply_metadata,
        checkpoint_update: None,
        outcome: ReductionOutcome::NoOp,
        source_range: None,
        degraded_reason: None,
    }
}
