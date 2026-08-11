use anyhow::Result;

use crate::args::{SchedulerCommand, SchedulerRecoverStaleCommand};

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &SchedulerCommand) -> DispatchRoute {
    let action = match command {
        SchedulerCommand::Status { .. } => "status",
        SchedulerCommand::Queue { .. } => "queue",
        SchedulerCommand::Inspect { .. } => "inspect",
        SchedulerCommand::Retry { .. } => "retry",
        SchedulerCommand::Cancel { .. } => "cancel",
        SchedulerCommand::RecoverStale { .. } => "recover-stale",
    };
    DispatchRoute::new("scheduler", action)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: SchedulerCommand,
) -> CommandResult {
    match command {
        SchedulerCommand::Status { json } => super::rendered_outcome(
            crate::run_scheduler_status_command(context.client.endpoint().to_owned(), json).await,
        ),
        SchedulerCommand::Queue {
            kind,
            state,
            limit,
            json,
        } => super::rendered_outcome(
            crate::run_scheduler_queue_command(
                context.client.endpoint().to_owned(),
                crate::client::SchedulerQueueQuery {
                    kind,
                    execution_state: state,
                    limit,
                },
                json,
            )
            .await,
        ),
        SchedulerCommand::Inspect { kind, id, json } => super::rendered_outcome(
            crate::run_scheduler_inspect_command(
                context.client.endpoint().to_owned(),
                crate::client::SchedulerWorkRef { kind, work_id: id },
                json,
            )
            .await,
        ),
        SchedulerCommand::Retry {
            kind,
            id,
            expected_state,
            expected_updated_at,
            reason,
            json,
        } => super::rendered_outcome(
            crate::run_scheduler_retry_command(
                context.client.endpoint().to_owned(),
                crate::client::SchedulerMutationRequest {
                    work: crate::client::SchedulerWorkRef { kind, work_id: id },
                    expected_state,
                    expected_updated_at,
                    operator_reason: reason,
                },
                json,
            )
            .await,
        ),
        SchedulerCommand::Cancel {
            kind,
            id,
            expected_state,
            expected_updated_at,
            reason,
            json,
        } => super::rendered_outcome(
            crate::run_scheduler_cancel_command(
                context.client.endpoint().to_owned(),
                crate::client::SchedulerMutationRequest {
                    work: crate::client::SchedulerWorkRef { kind, work_id: id },
                    expected_state,
                    expected_updated_at,
                    operator_reason: reason,
                },
                json,
            )
            .await,
        ),
        SchedulerCommand::RecoverStale { command } => match command {
            SchedulerRecoverStaleCommand::Preview { kind, limit, json } => super::rendered_outcome(
                crate::run_scheduler_recover_stale_preview_command(
                    context.client.endpoint().to_owned(),
                    kind,
                    limit,
                    json,
                )
                .await,
            ),
            SchedulerRecoverStaleCommand::Apply {
                preview_token,
                reason,
                json,
            } => super::rendered_outcome(
                crate::run_scheduler_recover_stale_apply_command(
                    context.client.endpoint().to_owned(),
                    preview_token,
                    reason,
                    json,
                )
                .await,
            ),
        },
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: SchedulerCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
