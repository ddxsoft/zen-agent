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
            expected_revision,
        } => {
            crate::commands::skill_usage::dispatch_skill_use(
                context,
                session_id,
                skill_name,
                confirm,
                expected_revision,
            )
            .await
        }
        SkillCommand::Remove {
            session_id,
            skill_name,
        } => {
            let snapshot = crate::commands::skill_usage::request_skill_remove_on_client(
                &context.client.skills(),
                session_id,
                skill_name,
            )
            .await
            .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::commands::skill_usage::format_skill_remove(&snapshot);
            let data = serde_json::to_value(snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillCommand::Status {
            session_id,
            workspace_id,
            page_size,
            page_token,
            refresh,
        } => {
            let snapshot = context
                .client
                .skills()
                .get_skill_usage(crate::client::GetSkillUsageRequest {
                    session_id,
                    workspace_id,
                    page_size,
                    page_token,
                    refresh,
                })
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let snapshot = zen_agent_presentation::operator_safe_skill_usage(&snapshot);
            let rendered = crate::commands::skill_usage::format_skill_usage_status(&snapshot);
            let data = serde_json::to_value(snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillCommand::Catalog { command } => dispatch_catalog(context, command).await,
        SkillCommand::Packages { command } => dispatch_packages(context, command).await,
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

async fn dispatch_catalog(context: &CommandContext, command: SkillsCommand) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let skills = context.client.skills();
    match command {
        SkillsCommand::List {
            refresh,
            workspace_id,
        } => {
            let snapshot = skills
                .list_skill_catalog(refresh, workspace_id)
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_skill_catalog_list(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillsCommand::Explain {
            skill_name,
            refresh,
            workspace_id,
        } => {
            let snapshot = skills
                .explain_skill_catalog(skill_name, refresh, workspace_id)
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_skill_catalog_explain(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillsCommand::Recommend {
            prompt,
            active_skills,
            limit,
            workspace_id,
        } => {
            let snapshot = skills
                .recommend_skills(
                    crate::client::RecommendSkillsRequest {
                        prompt_preview: prompt,
                        session_id: None,
                        active_skill_names: active_skills,
                        limit,
                    },
                    workspace_id,
                )
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format_skill_recommendation_summary(&snapshot);
            let data = serde_json::to_value(&snapshot)
                .map_err(|_| crate::output::CliError::output_write_failed())?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillsCommand::Create {
            name,
            description,
            category,
            tags,
        } => super::rendered_outcome(
            crate::run_skills_create_command(endpoint, name, description, category, tags).await,
        ),
        SkillsCommand::Check { name } => {
            super::rendered_outcome(crate::run_skills_check_command(endpoint, name).await)
        }
        SkillsCommand::DryRun { name, prompt } => {
            super::rendered_outcome(crate::run_skills_dry_run_command(endpoint, name, prompt).await)
        }
        SkillsCommand::FeedbackSummary { name } => {
            super::rendered_outcome(crate::run_skill_feedback_summary_command(endpoint, name).await)
        }
        SkillsCommand::Feedback { name, choice } => {
            let request = crate::build_explicit_skill_feedback_request(name, None, choice.choice())
                .map_err(super::map_anyhow_error)?;
            super::rendered_outcome(
                crate::run_record_skill_feedback_command(endpoint, request).await,
            )
        }
    }
}

async fn dispatch_packages(
    context: &CommandContext,
    command: SkillPackageCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let skills = context.client.skills();
    match command {
        SkillPackageCommand::List { workspace_id } => {
            let packages = skills
                .list_skill_packages(workspace_id)
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format_skill_package_list(&packages);
            let data = serde_json::json!(packages
                .iter()
                .map(|p| serde_json::json!({
                    "name": p.name,
                    "runtime_state": p.runtime_state,
                    "source": p.source,
                    "scan_verdict": p.scan_verdict,
                    "readiness_state": p.readiness_state,
                    "reason_code": p.reason_code,
                    "attach_decision": p.attach_decision,
                    "is_attachable": p.is_attachable,
                }))
                .collect::<Vec<_>>());
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::Inspect { skill_name } => super::rendered_outcome(
            crate::run_skill_packages_inspect_command(endpoint, skill_name).await,
        ),
        SkillPackageCommand::View {
            skill_name,
            relative_path,
        } => super::rendered_outcome(
            crate::run_skill_packages_view_command(endpoint, skill_name, relative_path).await,
        ),
        SkillPackageCommand::Disable {
            skill_name,
            reason,
            workspace_id,
        } => {
            let state = skills
                .set_skill_package_state(skill_name, "disabled".to_owned(), reason, workspace_id)
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format_skill_package_state_line(&state);
            let data = serde_json::json!({
                "skill_name": state.skill_name,
                "runtime_state": state.runtime_state,
                "disabled_reason": state.disabled_reason,
                "updated_at": state.updated_at,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::Enable {
            skill_name,
            workspace_id,
        } => {
            let state = skills
                .set_skill_package_state(
                    skill_name,
                    "enabled".to_owned(),
                    String::new(),
                    workspace_id,
                )
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = format_skill_package_state_line(&state);
            let data = serde_json::json!({
                "skill_name": state.skill_name,
                "runtime_state": state.runtime_state,
                "disabled_reason": state.disabled_reason,
                "updated_at": state.updated_at,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::Explain { skill_name } => super::rendered_outcome(
            crate::run_skill_packages_explain_command(endpoint, skill_name).await,
        ),
    }
}

fn format_skill_recommendation_summary(
    snapshot: &crate::client::SkillRecommendationSnapshot,
) -> String {
    if snapshot.entries.is_empty() {
        return format!("recommendations: 0 ({})", snapshot.human_summary);
    }
    snapshot
        .entries
        .iter()
        .map(|entry| {
            format!(
                "{} | score={} | posture={} | {}",
                entry.identity.stable_name,
                entry.final_score,
                entry.posture.as_str(),
                entry.human_summary
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_skill_package_list(packages: &[crate::client::SkillPackageSummarySnapshot]) -> String {
    packages
        .iter()
        .map(|package| {
            format!(
                "skill_package: {}\n  state: {}\n  source: {}\n  scan_verdict: {}\n  readiness: {}",
                package.name,
                package.runtime_state,
                package.source,
                package.scan_verdict,
                package.readiness_state
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_skill_package_state_line(state: &crate::client::SkillPackageStateSnapshot) -> String {
    format!(
        "skill_package: {}\n  state: {}\n  disabled_reason: {}\n  updated_at: {}",
        state.skill_name, state.runtime_state, state.disabled_reason, state.updated_at
    )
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
