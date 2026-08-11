use anyhow::Result;

use crate::args::KnowledgeCommand;

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &KnowledgeCommand) -> DispatchRoute {
    let action = match command {
        KnowledgeCommand::List { .. } => "list",
        KnowledgeCommand::Inspect { .. } => "inspect",
        KnowledgeCommand::Check { .. } => "check",
        KnowledgeCommand::Search { .. } => "search",
    };
    DispatchRoute::new("knowledge", action)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: KnowledgeCommand,
) -> CommandResult {
    match command {
        KnowledgeCommand::List { json } => super::rendered_outcome(
            crate::run_knowledge_list_command(context.client.endpoint().to_owned(), json).await,
        ),
        KnowledgeCommand::Inspect { backend_id, json } => super::rendered_outcome(
            crate::run_knowledge_inspect_command(
                context.client.endpoint().to_owned(),
                backend_id,
                json,
            )
            .await,
        ),
        KnowledgeCommand::Check { backend_id, json } => super::rendered_outcome(
            crate::run_knowledge_check_command(
                context.client.endpoint().to_owned(),
                backend_id,
                json,
            )
            .await,
        ),
        KnowledgeCommand::Search {
            query,
            backend_ids,
            json,
        } => super::rendered_outcome(
            crate::run_knowledge_search_command(
                context.client.endpoint().to_owned(),
                crate::client::KnowledgeSearchCommand {
                    query_text: query,
                    backend_ids,
                    source_ids: Vec::new(),
                    metadata_filter: std::collections::BTreeMap::new(),
                    top_k: 8,
                    token_budget: 2_048,
                    timeout_ms: 2_000,
                },
                json,
            )
            .await,
        ),
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: KnowledgeCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
