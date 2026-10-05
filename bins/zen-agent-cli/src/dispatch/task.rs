use anyhow::Result;

use crate::args::{TaskCommand, TaskGraphCommand, TaskGraphPlanCommand};

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &TaskCommand) -> DispatchRoute {
    let action = match command {
        TaskCommand::List { .. } => "list",
        TaskCommand::Get { .. } => "get",
        TaskCommand::Inspect { .. } => "inspect",
        TaskCommand::Cancel { .. } => "cancel",
        TaskCommand::Watch { .. } => "watch",
        TaskCommand::Graph { .. } => "graph",
    };
    DispatchRoute::new("task", action)
}

pub(crate) async fn dispatch(context: &CommandContext, command: TaskCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: TaskCommand,
) -> CommandResult {
    match command {
        TaskCommand::List { json } => {
            let endpoint = context.client.endpoint().to_owned();
            let tasks = crate::client::list_tasks(endpoint)
                .await
                .map_err(|e| crate::output::CliError::from_client(&e))?;
            let mut session = zen_agent_presentation::ProjectionSession::new("cli:tasks");
            let document = zen_agent_presentation::project_tasks(&tasks, &mut session);
            let human = crate::output::presentation::format_tasks(&document)
                .map_err(|e| super::map_anyhow_error(anyhow::anyhow!(e)))?;
            let data = crate::tasks_json_value(tasks);
            let legacy = if json {
                Some(
                    crate::output::success_envelope(data.clone())
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&data, human, legacy)
        }
        TaskCommand::Get { task_id } => {
            let task = crate::client::get_task(context.client.endpoint().to_owned(), task_id)
                .await
                .map_err(|e| crate::output::CliError::from_client(&e))?
                .ok_or_else(|| super::map_anyhow_error(anyhow::anyhow!("task not found")))?;
            let data = crate::tasks_json_value(vec![task.clone()])["tasks"][0].clone();
            super::snapshot_outcome(
                &data,
                crate::commands::format_task_snapshot(task).map_err(super::map_anyhow_error)?,
                None,
            )
        }
        TaskCommand::Inspect {
            task_id,
            after_sequence_no,
            limit,
            json,
        } => {
            let snapshot = crate::client::get_task_diagnostics(
                context.client.endpoint().to_owned(),
                task_id,
                after_sequence_no,
                limit,
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let data = crate::task_diagnostics_json_value(snapshot.clone());
            let legacy = if json {
                Some(
                    crate::output::success_envelope(data.clone())
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(
                &data,
                crate::commands::format_task_diagnostics_snapshot(snapshot)
                    .map_err(super::map_anyhow_error)?,
                legacy,
            )
        }
        TaskCommand::Cancel { task_id, note } => {
            let task =
                crate::client::cancel_task(context.client.endpoint().to_owned(), task_id, note)
                    .await
                    .map_err(|e| crate::output::CliError::from_client(&e))?;
            let data = crate::tasks_json_value(vec![task.clone()])["tasks"][0].clone();
            super::snapshot_outcome(
                &data,
                crate::commands::format_cancelled_task_snapshot(task)
                    .map_err(super::map_anyhow_error)?,
                None,
            )
        }
        TaskCommand::Watch { task_id, limit } => {
            let events = crate::client::watch_task_events_until(
                context.client.endpoint().to_owned(),
                task_id,
                1,
                limit,
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let data = serde_json::json!({"events": events.iter().map(|e| serde_json::json!({"task_id":e.task_id,"sequence_no":e.sequence_no,"event_type":e.event_type,"payload":crate::output::error::sanitize_json_value(&serde_json::from_str(&e.payload_json).unwrap_or(serde_json::Value::Null))})).collect::<Vec<_>>()});
            super::snapshot_outcome(
                &data,
                crate::commands::format_task_event_snapshots(events)
                    .map_err(super::map_anyhow_error)?,
                None,
            )
        }
        TaskCommand::Graph { command } => {
            dispatch_graph(context.client.endpoint().to_owned(), command).await
        }
    }
}

async fn dispatch_graph(endpoint: String, command: TaskGraphCommand) -> CommandResult {
    match command {
        TaskGraphCommand::List { limit } => {
            super::rendered_outcome(crate::run_task_graph_list_command(endpoint, limit).await)
        }
        TaskGraphCommand::Inspect { task_id } => {
            super::rendered_outcome(crate::run_task_graph_inspect_command(endpoint, task_id).await)
        }
        TaskGraphCommand::Plan { command } => match command {
            TaskGraphPlanCommand::Create {
                parent_task_id,
                goal,
                toolsets,
                sandbox_capabilities,
                budget_cap_units,
                approval_posture,
                reason,
            } => super::rendered_outcome(
                crate::run_task_graph_plan_create_command(
                    endpoint,
                    crate::client::CreateDelegatedTaskPlanCommand {
                        parent_task_id,
                        goal,
                        requested_toolsets: toolsets,
                        requested_sandbox_capabilities: sandbox_capabilities,
                        requested_budget_cap_units: budget_cap_units,
                        requested_approval_posture: approval_posture,
                        operator_reason: reason,
                    },
                )
                .await,
            ),
            TaskGraphPlanCommand::Approve { plan_id, reason } => super::rendered_outcome(
                crate::run_task_graph_plan_review_command(
                    endpoint,
                    plan_id,
                    "APPROVED".to_owned(),
                    reason,
                )
                .await,
            ),
            TaskGraphPlanCommand::Reject { plan_id, reason } => super::rendered_outcome(
                crate::run_task_graph_plan_review_command(
                    endpoint,
                    plan_id,
                    "REJECTED".to_owned(),
                    reason,
                )
                .await,
            ),
        },
        TaskGraphCommand::CancelChild {
            child_task_id,
            note,
        } => super::rendered_outcome(
            crate::run_task_graph_cancel_child_command(endpoint, child_task_id, note).await,
        ),
        TaskGraphCommand::Cancel { root_task_id, note } => super::rendered_outcome(
            crate::run_task_graph_cancel_command(endpoint, root_task_id, note).await,
        ),
        TaskGraphCommand::ResumeParent {
            parent_task_id,
            reason,
        } => super::rendered_outcome(
            crate::run_task_graph_resume_parent_command(endpoint, parent_task_id, reason).await,
        ),
    }
}
