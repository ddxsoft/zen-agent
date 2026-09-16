use crate::args::ApprovalCommand;

use super::{CommandContext, CommandResult};

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: ApprovalCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        ApprovalCommand::Approve {
            approval_request_id,
            note,
            scope,
            remember,
        } => {
            if remember {
                crate::run_approve_command_with_remember(endpoint, approval_request_id, note, true)
                    .await
            } else {
                crate::run_approve_command_with_scope(
                    endpoint,
                    approval_request_id,
                    note,
                    scope.into(),
                )
                .await
            }
        }
        ApprovalCommand::Deny {
            approval_request_id,
            note,
        } => crate::run_deny_command(endpoint, approval_request_id, note).await,
        ApprovalCommand::Remembered => crate::run_remembered_approvals_command(endpoint).await,
        ApprovalCommand::RevokeRemembered {
            remembered_approval_id,
        } => crate::run_revoke_remembered_approval_command(endpoint, remembered_approval_id).await,
    };
    super::rendered_outcome(result)
}
