use serde_json::json;
use zen_agent_domain::{SessionId, TodoWriteInput, TodoWriteOutcome};
use zen_agent_ports::{ToolExecutionResult, TurnInteractionStorePort};

pub(crate) async fn write_execution_todo(
    store: &dyn TurnInteractionStorePort,
    session: &SessionId,
    input_json: &str,
    default_plan_mode: bool,
) -> anyhow::Result<ToolExecutionResult> {
    let input = match serde_json::from_str::<TodoWriteInput>(input_json) {
        Ok(input) => input,
        Err(_) => return Ok(rejection("todo.invalid_input")),
    };
    if let Err(error) = input.validate() {
        return Ok(rejection(&error.to_string()));
    }
    let output = match store
        .write_execution_todo(session, input, default_plan_mode)
        .await
    {
        Ok(TodoWriteOutcome::Updated(todo)) => serde_json::to_value(todo)?,
        Ok(TodoWriteOutcome::Conflict(todo)) => json!({
            "status": "conflict", "reason_code": "todo.revision_conflict",
            "current_revision": todo.revision, "items": todo.items,
        }),
        Err(error) if error.to_string() == "plan_mode.mutation_blocked" => {
            return Ok(rejection("plan_mode.mutation_blocked"));
        }
        Err(error) => return Err(error),
    };
    Ok(ToolExecutionResult::succeeded(output.to_string()))
}

fn rejection(reason: &str) -> ToolExecutionResult {
    ToolExecutionResult::succeeded(json!({"status": "rejected", "reason_code": reason}).to_string())
}
