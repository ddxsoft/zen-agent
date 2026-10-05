use anyhow::Result;

use crate::args::{
    LearningIntentCommand, SkillCandidateCommand, SkillCommand, SkillLifecycleCommand,
    SkillPackageCommand, SkillsCommand,
};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &SkillCommand) -> DispatchRoute {
    let action = match command {
        SkillCommand::Use { .. } => "use",
        SkillCommand::Remove { .. } => "remove",
        SkillCommand::Status { .. } => "status",
        SkillCommand::Catalog { .. } => "catalog",
        SkillCommand::Packages { .. } => "packages",
        SkillCommand::Candidates { .. } => "candidates",
        SkillCommand::LearningIntents { .. } => "learning-intents",
        SkillCommand::Lifecycle { .. } => "lifecycle",
        SkillCommand::Extensions => "extensions",
    };
    DispatchRoute::new("skill", action)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: SkillCommand,
) -> CommandResult {
    match command {
        SkillCommand::Use {
            session_id,
            skill_name,
            confirm,
        } => {
            crate::commands::skill_usage::dispatch_skill_use(
                context, session_id, skill_name, confirm,
            )
            .await
        }
        SkillCommand::Remove {
            session_id,
            skill_name,
        } => {
            let snapshot = crate::commands::skill_usage::request_skill_remove(
                context.client.endpoint().into(),
                session_id,
                skill_name,
            )
            .await
            .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format!(
                "{}\n{}",
                snapshot.mutation.human_summary,
                crate::commands::skill_usage::format_skill_usage_status(&snapshot.usage)
            );
            let data = serde_json::to_value(snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillCommand::Status {
            session_id,
            page_size,
            page_token,
            refresh,
        } => {
            let snapshot = crate::client::get_session_skill_usage(
                context.client.endpoint().into(),
                crate::client::GetSessionSkillUsageRequest {
                    session_id,
                    page_size,
                    page_token,
                    refresh,
                },
            )
            .await
            .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::commands::skill_usage::format_skill_usage_status(&snapshot);
            let data = serde_json::to_value(snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillCommand::Catalog {
            command: SkillsCommand::List { refresh, .. },
        } => {
            let snapshot =
                crate::client::list_skill_catalog(context.client.endpoint().to_owned(), refresh)
                    .await
                    .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_skill_catalog_list(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillCommand::Catalog { command } => {
            dispatch_catalog(context.client.endpoint().to_owned(), command).await
        }
        SkillCommand::Packages { command } => {
            dispatch_packages(context.client.endpoint().to_owned(), command).await
        }
        SkillCommand::Candidates { command } => {
            dispatch_candidates(context.client.endpoint().to_owned(), command).await
        }
        SkillCommand::LearningIntents { command } => {
            dispatch_learning_intents(context.client.endpoint().to_owned(), command).await
        }
        SkillCommand::Lifecycle { command } => {
            dispatch_lifecycle(context.client.endpoint().to_owned(), command).await
        }
        SkillCommand::Extensions => super::rendered_outcome(
            crate::run_extensions_command(context.client.endpoint().to_owned()).await,
        ),
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: SkillCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

async fn dispatch_catalog(endpoint: String, command: SkillsCommand) -> CommandResult {
    let result = match command {
        SkillsCommand::List { refresh, json } => {
            if json {
                crate::run_skills_list_json_command(endpoint, refresh).await
            } else {
                crate::run_skills_list_command(endpoint, refresh).await
            }
        }
        SkillsCommand::Explain {
            skill_name,
            refresh,
            json,
        } => {
            if json {
                crate::run_skills_explain_json_command(endpoint, skill_name, refresh).await
            } else {
                crate::run_skills_explain_command(endpoint, skill_name, refresh).await
            }
        }
        SkillsCommand::Recommend {
            prompt,
            active_skills,
            limit,
            json,
        } => {
            if json {
                crate::run_skills_recommend_json_command(endpoint, prompt, active_skills, limit)
                    .await
            } else {
                crate::run_skills_recommend_command(endpoint, prompt, active_skills, limit).await
            }
        }
        SkillsCommand::Create {
            name,
            description,
            category,
            tags,
            json,
        } => {
            if json {
                crate::run_skills_create_json_command(endpoint, name, description, category, tags)
                    .await
            } else {
                crate::run_skills_create_command(endpoint, name, description, category, tags).await
            }
        }
        SkillsCommand::Check { name, json } => {
            if json {
                crate::run_skills_check_json_command(endpoint, name).await
            } else {
                crate::run_skills_check_command(endpoint, name).await
            }
        }
        SkillsCommand::DryRun { name, prompt, json } => {
            if json {
                crate::run_skills_dry_run_json_command(endpoint, name, prompt).await
            } else {
                crate::run_skills_dry_run_command(endpoint, name, prompt).await
            }
        }
        SkillsCommand::FeedbackSummary { name, json } => {
            if json {
                crate::run_skill_feedback_summary_json_command(endpoint, name).await
            } else {
                crate::run_skill_feedback_summary_command(endpoint, name).await
            }
        }
        SkillsCommand::Feedback { name, choice, json } => {
            let request = crate::build_explicit_skill_feedback_request(name, None, choice.choice())
                .map_err(super::map_anyhow_error)?;
            if json {
                crate::run_record_skill_feedback_json_command(endpoint, request).await
            } else {
                crate::run_record_skill_feedback_command(endpoint, request).await
            }
        }
    };
    super::rendered_outcome(result)
}

async fn dispatch_packages(endpoint: String, command: SkillPackageCommand) -> CommandResult {
    let result = match command {
        SkillPackageCommand::List => crate::run_skill_packages_list_command(endpoint).await,
        SkillPackageCommand::Inspect { skill_name } => {
            crate::run_skill_packages_inspect_command(endpoint, skill_name).await
        }
        SkillPackageCommand::View {
            skill_name,
            relative_path,
        } => crate::run_skill_packages_view_command(endpoint, skill_name, relative_path).await,
        SkillPackageCommand::Disable { skill_name, reason } => {
            crate::run_skill_packages_disable_command(endpoint, skill_name, reason).await
        }
        SkillPackageCommand::Enable { skill_name } => {
            crate::run_skill_packages_enable_command(endpoint, skill_name).await
        }
        SkillPackageCommand::Explain { skill_name } => {
            crate::run_skill_packages_explain_command(endpoint, skill_name).await
        }
    };
    super::rendered_outcome(result)
}

async fn dispatch_candidates(endpoint: String, command: SkillCandidateCommand) -> CommandResult {
    let result = match command {
        SkillCandidateCommand::List { state, limit } => {
            crate::run_skill_candidate_list_command(endpoint, state, limit as usize).await
        }
        SkillCandidateCommand::Inspect { skill_candidate_id } => {
            crate::run_skill_candidate_get_command(endpoint, skill_candidate_id).await
        }
        SkillCandidateCommand::Accept {
            skill_candidate_id,
            note,
        } => {
            crate::run_skill_candidate_review_command(
                endpoint,
                skill_candidate_id,
                "ACCEPTED".to_owned(),
                note,
            )
            .await
        }
        SkillCandidateCommand::Reject {
            skill_candidate_id,
            note,
        } => {
            crate::run_skill_candidate_review_command(
                endpoint,
                skill_candidate_id,
                "REJECTED".to_owned(),
                note,
            )
            .await
        }
        SkillCandidateCommand::Archive {
            skill_candidate_id,
            note,
        } => {
            crate::run_skill_candidate_review_command(
                endpoint,
                skill_candidate_id,
                "ARCHIVED".to_owned(),
                note,
            )
            .await
        }
    };
    super::rendered_outcome(result)
}

async fn dispatch_learning_intents(
    endpoint: String,
    command: LearningIntentCommand,
) -> CommandResult {
    let result = match command {
        LearningIntentCommand::List { state, limit } => {
            crate::run_learning_intent_list_command(endpoint, state, limit as usize).await
        }
        LearningIntentCommand::Approve {
            learning_intent_id,
            reviewed_by,
            note,
        } => {
            crate::run_learning_intent_review_command(
                endpoint,
                learning_intent_id,
                "APPROVED".to_owned(),
                reviewed_by,
                note,
            )
            .await
        }
        LearningIntentCommand::Reject {
            learning_intent_id,
            reviewed_by,
            note,
        } => {
            crate::run_learning_intent_review_command(
                endpoint,
                learning_intent_id,
                "REJECTED".to_owned(),
                reviewed_by,
                note,
            )
            .await
        }
        LearningIntentCommand::Route {
            learning_intent_id,
            operator_id,
            note,
        } => {
            crate::run_learning_intent_route_command(
                endpoint,
                learning_intent_id,
                operator_id,
                note,
            )
            .await
        }
    };
    super::rendered_outcome(result)
}

async fn dispatch_lifecycle(endpoint: String, command: SkillLifecycleCommand) -> CommandResult {
    let result = match command {
        SkillLifecycleCommand::Import {
            skill_candidate_id,
            note,
        } => crate::run_skill_lifecycle_import_command(endpoint, skill_candidate_id, note).await,
        SkillLifecycleCommand::ImportPackage { skill_name, note } => {
            crate::run_skill_lifecycle_import_package_command(endpoint, skill_name, note).await
        }
        SkillLifecycleCommand::ExportPackage {
            skill_registry_entry_id,
            target,
            overwrite,
            note,
        } => {
            crate::run_skill_lifecycle_export_package_command(
                endpoint,
                skill_registry_entry_id,
                target,
                overwrite,
                note,
            )
            .await
        }
        SkillLifecycleCommand::List { state, limit } => {
            crate::run_skill_lifecycle_list_command(endpoint, state, limit as usize).await
        }
        SkillLifecycleCommand::Activate {
            skill_registry_entry_id,
            skill_version_id,
        } => {
            crate::run_skill_lifecycle_activate_command(
                endpoint,
                skill_registry_entry_id,
                skill_version_id,
            )
            .await
        }
        SkillLifecycleCommand::Disable {
            skill_registry_entry_id,
        } => crate::run_skill_lifecycle_disable_command(endpoint, skill_registry_entry_id).await,
        SkillLifecycleCommand::Retire {
            skill_registry_entry_id,
        } => crate::run_skill_lifecycle_retire_command(endpoint, skill_registry_entry_id).await,
        SkillLifecycleCommand::Rollback {
            skill_registry_entry_id,
            target_skill_version_id,
        } => {
            crate::run_skill_lifecycle_rollback_command(
                endpoint,
                skill_registry_entry_id,
                target_skill_version_id,
            )
            .await
        }
    };
    super::rendered_outcome(result)
}
