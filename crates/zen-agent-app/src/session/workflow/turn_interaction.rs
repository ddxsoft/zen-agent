use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalSource, InteractionBinding, InteractionCheckpoint, InteractionId, InteractionKind,
    InteractionModelRoute, ModelMessage, ModelToolCall, NewTurnInteraction, PlanSubmission,
    SessionRecord, TaskLifecycleState, TaskRecord, UserQuestion,
};
use zen_agent_ports::TurnInteractionStorePort;

use crate::{
    app::composition::RuntimeArchitecture,
    session::{api::SubmitPromptResult, cancellation::TurnExecutionContext},
};

pub(crate) async fn park(
    runtime: &RuntimeArchitecture,
    store: &dyn TurnInteractionStorePort,
    turn: &TurnExecutionContext,
    session: &SessionRecord,
    task: &TaskRecord,
    call: &ModelToolCall,
    messages: &[ModelMessage],
    next_sequence_no: i64,
    approval_source: ApprovalSource,
    remaining_model_steps: usize,
    unknown_or_invisible_reject_count: u32,
) -> Result<std::result::Result<SubmitPromptResult, ModelMessage>> {
    let reject = |reason: &str| {
        Err(ModelMessage::tool(
            &call.tool_call_id,
            Some(call.tool_name.clone()),
            json!({"status": "rejected", "reason_code": reason}).to_string(),
        ))
    };
    let Some(kind) = InteractionKind::for_tool(&call.tool_name) else {
        return Ok(reject("interaction.tool_unavailable"));
    };
    let Some((origin, capabilities)) = turn.interactions().filter(|(_, caps)| caps.contains(&kind))
    else {
        return Ok(reject("interaction.tool_unavailable"));
    };
    if remaining_model_steps == 0 {
        return Ok(reject("interaction.model_steps_exhausted"));
    }
    let input = match runtime
        .tool_service()
        .admit_interaction_call(session, task, turn, call)
        .await
    {
        Ok(input) => input,
        Err(_) => return Ok(reject("interaction.tool_blocked")),
    };
    let payload = match interaction_payload(kind, &input) {
        Ok(payload) => payload,
        Err(_) => return Ok(reject("interaction.invalid_input")),
    };
    let route = turn
        .interaction_model_route()
        .ok_or_else(|| anyhow!("interaction.model_route_unavailable"))?;
    let profile_id =
        zen_agent_ports::current_model_route_scope().and_then(|scope| scope.profile_id);
    let now = OffsetDateTime::now_utc();
    let interaction = NewTurnInteraction {
        interaction_id: InteractionId(Uuid::new_v4()),
        binding: InteractionBinding {
            owner_id: session.owner_id,
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.clone(),
            task_id: task.task_id.clone(),
            turn_id: task.turn_id.clone(),
            tool_call_id: call.tool_call_id.clone(),
        },
        kind,
        payload,
        plan_mode_default: runtime.options().plan_mode.default_enabled(),
        checkpoint: InteractionCheckpoint {
            origin: *origin,
            project_id: session.project_id,
            route: InteractionModelRoute {
                route_id: route.route_id,
                provider: route.provider,
                model: route.model,
                profile_id,
            },
            capabilities: capabilities.clone(),
            prompt_mode: zen_agent_domain::InteractionPromptMode::Normal,
            approval_source,
            remaining_model_steps,
            unknown_or_invisible_reject_count,
            next_event_sequence: next_sequence_no,
            messages: messages.to_vec(),
        },
        expires_at: now + Duration::hours(24),
    };
    let _phase = turn.enter_phase(crate::session::cancellation::TurnPhase::Continuation)?;
    if let Err(error) = store
        .pause_for_interaction(&interaction, turn.active_interaction_claim(), now)
        .await
    {
        return match error.to_string().as_str() {
            reason @ ("interaction.plan_mode_inactive"
            | "interaction.plan_review_pending"
            | "interaction.revision_conflict") => Ok(reject(reason)),
            _ => Err(error),
        };
    }
    Ok(Ok(SubmitPromptResult {
        session_id: session.session_id.0.to_string(),
        turn_id: task.turn_id.clone(),
        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
        workspace_id: session.workspace_id.clone(),
        assistant_text: String::new(),
        runtime_event_count: usize::try_from(next_sequence_no)?,
        last_event_type: Some("TaskStateChanged".to_owned()),
        task_id: task.task_id.0.to_string(),
        task_lifecycle_state: TaskLifecycleState::WaitingInteraction.as_str().to_owned(),
        approval_request_id: None,
        approval_request_state: None,
        background_job_id: None,
        background_job_state: None,
    }))
}

fn interaction_payload(kind: InteractionKind, input: &str) -> Result<Value> {
    match kind {
        InteractionKind::Question => {
            let question: UserQuestion = serde_json::from_str(input)?;
            question.validate()?;
            Ok(serde_json::to_value(question)?)
        }
        InteractionKind::PlanReview => {
            let submission: PlanSubmission = serde_json::from_str(input)?;
            submission.validate()?;
            Ok(serde_json::to_value(submission)?)
        }
    }
}
