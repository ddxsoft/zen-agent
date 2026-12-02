use anyhow::Result;

use crate::args::{
    LearningIntentCommand, SkillCandidateCommand, SkillCommand, SkillLifecycleCommand,
    SkillPackageCommand, SkillsCommand,
};

use super::{
    snapshot_outcome, CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute,
};
use crate::{client, output::CliError};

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
        } => {
            let snapshot = skills
                .create_skill_package(client::CreateSkillPackageRequest {
                    workspace_id: "default".into(),
                    name,
                    description,
                    category,
                    tags,
                })
                .await
                .map_err(|error| CliError::from_client(&error))?;
            snapshot_outcome(
                &snapshot,
                crate::format_skill_authoring_create(&snapshot),
                None,
            )
        }
        SkillsCommand::Check { name } => {
            let snapshot = skills
                .check_skill_package(client::CheckSkillPackageRequest {
                    workspace_id: "default".into(),
                    name,
                })
                .await
                .map_err(|error| CliError::from_client(&error))?;
            snapshot_outcome(
                &snapshot,
                crate::format_skill_authoring_check(&snapshot),
                None,
            )
        }
        SkillsCommand::DryRun { name, prompt } => {
            let snapshot = skills
                .dry_run_skill_package(client::DryRunSkillPackageRequest {
                    workspace_id: "default".into(),
                    name,
                    fixture_prompt: prompt,
                })
                .await
                .map_err(|error| CliError::from_client(&error))?;
            snapshot_outcome(
                &crate::output::skill_authoring_dry_run_data(&snapshot),
                crate::format_skill_authoring_dry_run(&snapshot),
                None,
            )
        }
        SkillsCommand::FeedbackSummary { name } => {
            let snapshot = skills
                .get_skill_effectiveness_feedback(client::GetSkillEffectivenessFeedbackRequest {
                    workspace_id: "default".into(),
                    stable_skill_name: name,
                    lifecycle_version_id: None,
                })
                .await
                .map_err(|error| CliError::from_client(&error))?;
            snapshot_outcome(
                &crate::SkillEffectivenessFeedbackView::from(&snapshot),
                crate::format_skill_effectiveness_feedback(&snapshot),
                None,
            )
        }
        SkillsCommand::Feedback { name, choice } => {
            let request = crate::build_explicit_skill_feedback_request(name, None, choice.choice())
                .map_err(super::map_anyhow_error)?;
            let snapshot = skills
                .record_explicit_skill_feedback(request)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let data = crate::skill_feedback::record_skill_feedback_json(&snapshot)
                .map_err(super::map_anyhow_error)?;
            Ok(CommandOutcome::success(CommandPayload::text(
                data,
                crate::skill_feedback::format_record_skill_feedback(&snapshot),
            )))
        }
    }
}

async fn dispatch_packages(
    context: &CommandContext,
    command: SkillPackageCommand,
) -> CommandResult {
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
        SkillPackageCommand::Inspect { skill_name } => {
            let package = skills
                .inspect_skill_package(skill_name)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let rendered = crate::commands::format_skill_package_inspect(&package);
            let data = skill_package_inspect_data(&package);
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        SkillPackageCommand::View {
            skill_name,
            relative_path,
        } => {
            let view = skills
                .view_skill_package_file(skill_name, relative_path)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let rendered = crate::commands::format_skill_package_view(&view);
            let data = serde_json::json!({
                "skill_name": view.skill_name,
                "relative_path": view.relative_path,
                "size_bytes": view.size_bytes,
                "truncated": view.truncated,
                "content": view.content,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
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
        SkillPackageCommand::Explain { skill_name } => {
            let explanation = skills
                .explain_skill_package(skill_name)
                .await
                .map_err(|error| CliError::from_client(&error))?;
            let rendered = crate::commands::format_skill_package_explain(&explanation);
            let data = serde_json::json!({
                "skill_name": explanation.skill_name,
                "runtime_state": explanation.runtime_state,
                "attach_decision": explanation.attach_decision,
                "reason_code": explanation.reason_code,
                "reason": explanation.reason,
                "scan_verdict": explanation.scan_verdict,
                "disabled_reason": explanation.disabled_reason,
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
    }
}

fn skill_package_inspect_data(package: &client::SkillPackageInspectSnapshot) -> serde_json::Value {
    let linked_files = package
        .linked_files
        .iter()
        .map(|file| {
            serde_json::json!({
                "relative_path": file.relative_path,
                "kind": file.kind,
                "size_bytes": file.size_bytes,
            })
        })
        .collect::<Vec<_>>();
    let authoring_diagnostics = package.authoring_diagnostics.as_ref().map(|diagnostics| {
        let issues = diagnostics
            .issues
            .iter()
            .map(|issue| {
                serde_json::json!({
                    "reason_code": issue.reason_code,
                    "severity": issue.severity,
                    "source": issue.source,
                    "next_action": issue.next_action,
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "status": diagnostics.status,
            "issue_count": diagnostics.issue_count,
            "issues": issues,
        })
    });
    serde_json::json!({
        "name": package.name,
        "description": package.description,
        "version": package.version,
        "category": package.category,
        "runtime_state": package.runtime_state,
        "source": package.source,
        "format": package.format,
        "scan_verdict": package.scan_verdict,
        "reason_code": package.reason_code,
        "attach_decision": package.attach_decision,
        "is_attachable": package.is_attachable,
        "script_warning_count": package.script_warning_count,
        "unsafe_linked_file_count": package.unsafe_linked_file_count,
        "oversized_linked_file_count": package.oversized_linked_file_count,
        "redaction_marker": package.redaction_marker,
        "scan_reasons": package.scan_reasons,
        "requires_toolsets": package.requires_toolsets,
        "required_environment_variables": package.required_environment_variables,
        "required_config_keys": package.required_config_keys,
        "linked_files": linked_files,
        "disabled_reason": package.disabled_reason,
        "authoring_diagnostics": authoring_diagnostics,
    })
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
