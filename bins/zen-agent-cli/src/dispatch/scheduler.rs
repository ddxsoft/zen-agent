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
        SchedulerCommand::Status { json } => {
            let snapshot =
                crate::client::get_scheduler_status(context.client.endpoint().to_owned())
                    .await
                    .map_err(|e| crate::output::CliError::from_client(&e))?;
            let legacy = if json {
                Some(
                    crate::format_scheduler_status_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, crate::format_scheduler_status(&snapshot), legacy)
        }
        SchedulerCommand::Queue {
            kind,
            state,
            limit,
            json,
        } => {
            let snapshot = crate::client::list_scheduler_queue(
                context.client.endpoint().to_owned(),
                crate::client::SchedulerQueueQuery {
                    kind,
                    execution_state: state,
                    limit,
                },
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let legacy = if json {
                Some(
                    crate::format_scheduler_queue_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, crate::format_scheduler_queue(&snapshot), legacy)
        }
        SchedulerCommand::Inspect { kind, id, json } => {
            let snapshot = crate::client::inspect_scheduler_work(
                context.client.endpoint().to_owned(),
                crate::client::SchedulerWorkRef { kind, work_id: id },
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let legacy = if json {
                Some(
                    crate::format_scheduler_work_detail_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(
                &snapshot,
                crate::format_scheduler_work_detail(&snapshot),
                legacy,
            )
        }
        SchedulerCommand::Retry {
            kind,
            id,
            expected_state,
            expected_updated_at,
            reason,
            json,
        } => {
            let snapshot = crate::client::retry_scheduler_work(
                context.client.endpoint().to_owned(),
                crate::client::SchedulerMutationRequest {
                    work: crate::client::SchedulerWorkRef { kind, work_id: id },
                    expected_state,
                    expected_updated_at,
                    operator_reason: reason,
                },
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let legacy = if json {
                Some(
                    crate::format_scheduler_operation_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(
                &snapshot,
                crate::format_scheduler_operation(&snapshot),
                legacy,
            )
        }
        SchedulerCommand::Cancel {
            kind,
            id,
            expected_state,
            expected_updated_at,
            reason,
            json,
        } => {
            let snapshot = crate::client::cancel_scheduler_work(
                context.client.endpoint().to_owned(),
                crate::client::SchedulerMutationRequest {
                    work: crate::client::SchedulerWorkRef { kind, work_id: id },
                    expected_state,
                    expected_updated_at,
                    operator_reason: reason,
                },
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let legacy = if json {
                Some(
                    crate::format_scheduler_operation_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(
                &snapshot,
                crate::format_scheduler_operation(&snapshot),
                legacy,
            )
        }
        SchedulerCommand::RecoverStale { command } => match command {
            SchedulerRecoverStaleCommand::Preview { kind, limit, json } => {
                let snapshot = crate::client::preview_recover_stale_scheduler_work(
                    context.client.endpoint().to_owned(),
                    kind,
                    limit,
                )
                .await
                .map_err(|e| crate::output::CliError::from_client(&e))?;
                let legacy = if json {
                    Some(
                        crate::format_scheduler_recovery_previews_json(&snapshot)
                            .map_err(super::map_anyhow_error)?,
                    )
                } else {
                    None
                };
                super::snapshot_outcome(
                    &snapshot,
                    crate::format_scheduler_recovery_previews(&snapshot),
                    legacy,
                )
            }
            SchedulerRecoverStaleCommand::Apply {
                preview_token,
                reason,
                json,
            } => {
                let snapshot = crate::client::apply_recover_stale_scheduler_work(
                    context.client.endpoint().to_owned(),
                    preview_token,
                    reason,
                )
                .await
                .map_err(|e| crate::output::CliError::from_client(&e))?;
                let legacy = if json {
                    Some(
                        crate::format_scheduler_operation_json(&snapshot)
                            .map_err(super::map_anyhow_error)?,
                    )
                } else {
                    None
                };
                super::snapshot_outcome(
                    &snapshot,
                    crate::format_scheduler_operation(&snapshot),
                    legacy,
                )
            }
        },
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: SchedulerCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
