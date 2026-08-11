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
            if json {
                super::rendered_outcome(crate::run_tasks_json_command(endpoint).await)
            } else {
                super::rendered_outcome(crate::run_tasks_command(endpoint).await)
            }
        }
        TaskCommand::Get { task_id } => super::rendered_outcome(
            crate::run_task_command(context.client.endpoint().to_owned(), task_id).await,
        ),
        TaskCommand::Inspect {
            task_id,
            after_sequence_no,
            limit,
            json,
        } => {
            let endpoint = context.client.endpoint().to_owned();
            if json {
                super::rendered_outcome(
                    crate::run_inspect_task_json_command(
                        endpoint,
                        task_id,
                        after_sequence_no,
                        limit,
                    )
                    .await,
                )
            } else {
                super::rendered_outcome(
                    crate::run_inspect_task_command(endpoint, task_id, after_sequence_no, limit)
                        .await,
                )
            }
        }
        TaskCommand::Cancel { task_id, note } => super::rendered_outcome(
            crate::run_cancel_task_command(context.client.endpoint().to_owned(), task_id, note)
                .await,
        ),
        TaskCommand::Watch { task_id, limit } => super::rendered_outcome(
            crate::run_watch_task_command(context.client.endpoint().to_owned(), task_id, limit)
                .await,
        ),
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
