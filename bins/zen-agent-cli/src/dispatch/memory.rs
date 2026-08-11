use crate::args::{MemoryImportanceCommand, OperatorMemoryCommand};

use super::{CommandContext, CommandResult};

pub(crate) async fn evidence(
    context: &CommandContext,
    workspace_id: String,
    goal_id: Option<String>,
    session_id: Option<String>,
    scope: String,
    limit: usize,
) -> CommandResult {
    super::rendered_outcome(
        crate::run_memory_evidence_list_command(
            context.client.endpoint().to_owned(),
            workspace_id,
            goal_id,
            session_id,
            scope,
            limit,
        )
        .await,
    )
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: OperatorMemoryCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        OperatorMemoryCommand::Recall {
            workspace_id,
            session_id,
            query,
            scopes,
            limit,
            min_score,
            char_budget,
            verbose_breakdown,
        } => {
            crate::run_memory_recall_command_with_options(
                endpoint,
                workspace_id,
                session_id,
                query,
                scopes,
                limit,
                min_score,
                char_budget,
                verbose_breakdown,
            )
            .await
        }
        OperatorMemoryCommand::Importance { command } => match command {
            MemoryImportanceCommand::List {
                workspace_id,
                review_state,
                limit,
            } => {
                crate::run_memory_importance_list_command(
                    endpoint,
                    workspace_id,
                    review_state,
                    limit,
                )
                .await
            }
            MemoryImportanceCommand::Commit {
                workspace_id,
                memory_id,
                operator_note,
            } => {
                crate::run_memory_importance_commit_command(
                    endpoint,
                    workspace_id,
                    memory_id,
                    operator_note,
                )
                .await
            }
            MemoryImportanceCommand::Override {
                workspace_id,
                memory_id,
                tag,
                operator_note,
            } => {
                crate::run_memory_importance_override_command(
                    endpoint,
                    workspace_id,
                    memory_id,
                    tag,
                    operator_note,
                )
                .await
            }
        },
        OperatorMemoryCommand::Quality { workspace_id } => {
            crate::run_memory_quality_command(endpoint, workspace_id).await
        }
    };
    super::rendered_outcome(result)
}
