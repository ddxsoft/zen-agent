use anyhow::Result;

use crate::args::KnowledgeCommand;

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &KnowledgeCommand) -> DispatchRoute {
    let action = match command {
        KnowledgeCommand::Feedback { .. } => "feedback",
        KnowledgeCommand::UsageReport { .. } => "usage-report",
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
        KnowledgeCommand::Feedback {
            session_id,
            search_id,
            request_id,
            label,
            source_id,
            content_version,
            json,
        } => {
            let snapshot = crate::client::record_knowledge_feedback(
                context.client.endpoint().to_owned(),
                crate::client::RecordKnowledgeFeedbackCommand {
                    session_id,
                    search_id,
                    request_id,
                    label,
                    source_id,
                    content_version,
                },
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let human = format!(
                "feedback_id: {}\nstored: {}\n",
                snapshot.feedback_id, snapshot.stored
            );
            let legacy = if json {
                Some(
                    crate::output::success_envelope(
                        serde_json::to_value(&snapshot)
                            .map_err(|e| super::map_anyhow_error(e.into()))?,
                    )
                    .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, human, legacy)
        }
        KnowledgeCommand::UsageReport {
            session_id,
            days,
            json,
        } => {
            let snapshot = crate::client::get_knowledge_usage(
                context.client.endpoint().to_owned(),
                session_id,
                days,
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            let human = crate::commands::format_usage(&snapshot);
            let legacy = if json {
                Some(
                    crate::output::success_envelope(
                        serde_json::to_value(&snapshot)
                            .map_err(|e| super::map_anyhow_error(e.into()))?,
                    )
                    .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, human, legacy)
        }
        KnowledgeCommand::List { json } => {
            let snapshot = crate::sanitize_knowledge_list(
                crate::client::list_knowledge_backends(context.client.endpoint().to_owned())
                    .await
                    .map_err(|e| crate::output::CliError::from_client(&e))?,
            );
            let legacy = if json {
                Some(
                    crate::format_knowledge_list_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, crate::format_knowledge_list(&snapshot), legacy)
        }
        KnowledgeCommand::Inspect { backend_id, json } => {
            let snapshot = crate::sanitize_knowledge_backend(
                crate::client::inspect_knowledge_backend(
                    context.client.endpoint().to_owned(),
                    backend_id,
                )
                .await
                .map_err(|e| crate::output::CliError::from_client(&e))?,
            );
            let legacy = if json {
                Some(
                    crate::format_knowledge_inspect_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(
                &snapshot,
                crate::format_knowledge_inspect(&snapshot),
                legacy,
            )
        }
        KnowledgeCommand::Check { backend_id, json } => {
            let mut snapshot = crate::client::check_knowledge_backend(
                context.client.endpoint().to_owned(),
                backend_id,
            )
            .await
            .map_err(|e| crate::output::CliError::from_client(&e))?;
            crate::sanitize_knowledge_check(&mut snapshot);
            let legacy = if json {
                Some(
                    crate::format_knowledge_check_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, crate::format_knowledge_check(&snapshot), legacy)
        }
        KnowledgeCommand::Search {
            query,
            backend_ids,
            json,
        } => {
            let snapshot = crate::sanitize_knowledge_search(
                crate::client::search_knowledge(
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
                )
                .await
                .map_err(|e| crate::output::CliError::from_client(&e))?,
            );
            let legacy = if json {
                Some(
                    crate::format_knowledge_search_json(&snapshot)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&snapshot, crate::format_knowledge_search(&snapshot), legacy)
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: KnowledgeCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
