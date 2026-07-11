use std::sync::Arc;

use zen_agent_domain::{
    ExecutableSourceKind, SkillAuthoringBudgetPosture, SkillAuthoringPosture,
    SkillAuthoringRequirementKind, SkillAuthoringSimulationPosture, SkillAuthoringWouldRequireKind,
    SkillReasonCode, ToolSource,
};
use zen_agent_ports::{ExtensionCatalogPort, ToolRegistryPort, ToolSpecQuery};

use super::skill_attachment_evaluator::{
    derive_available_tool_names_and_toolsets, evaluate_skill_package_attachment,
    SkillAttachmentDecision, SkillAttachmentPolicy, SkillRuntimeEnvironmentSnapshot,
};
use super::skill_authoring::{
    build_skill_authoring_dry_run_snapshot, validate_check_skill_package_request,
    CheckSkillPackageRequest, SkillAuthoringBlockSummaryInput, SkillAuthoringDryRunSnapshot,
    SkillAuthoringRequirementInput, SkillAuthoringSnapshotSafetyError,
    SkillAuthoringValidationError, SkillAuthoringWouldRequireInput,
    ValidatedDryRunSkillPackageRequest,
};
use super::skill_authoring_check::{load_skill_authoring_fresh_truth, SkillAuthoringCheckError};
use super::skill_prompt_renderer::{build_skill_index_entries, project_skill_authoring_render};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillAuthoringDryRunError {
    Validation(SkillAuthoringValidationError),
    NotFound { stable_name: String },
    CatalogReadFailed,
    MetadataReadFailed,
    SnapshotRejected(SkillAuthoringSnapshotSafetyError),
}
impl std::fmt::Display for SkillAuthoringDryRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Validation(error) => {
                write!(f, "skill authoring dry-run request is invalid: {error}")
            }
            Self::NotFound { stable_name } => write!(f, "skill package not found: {stable_name}"),
            Self::CatalogReadFailed => f.write_str("skill authoring catalog read failed"),
            Self::MetadataReadFailed => f.write_str("skill authoring tool metadata read failed"),
            Self::SnapshotRejected(error) => {
                write!(f, "skill authoring dry-run snapshot rejected: {error}")
            }
        }
    }
}
impl std::error::Error for SkillAuthoringDryRunError {}

pub async fn dry_run_skill_package_fresh(
    catalog: Arc<dyn ExtensionCatalogPort>,
    tools: Arc<dyn ToolRegistryPort>,
    request: ValidatedDryRunSkillPackageRequest,
) -> Result<SkillAuthoringDryRunSnapshot, SkillAuthoringDryRunError> {
    let check_request = validate_check_skill_package_request(CheckSkillPackageRequest {
        workspace_id: request.workspace_id().to_owned(),
        name: request.name().to_owned(),
    })
    .map_err(SkillAuthoringDryRunError::Validation)?;
    let truth = load_skill_authoring_fresh_truth(catalog.clone(), check_request)
        .await
        .map_err(map_check_error)?;
    let tool_specs = tools
        .list_tools(ToolSpecQuery::all())
        .await
        .map_err(|_| SkillAuthoringDryRunError::MetadataReadFailed)?;
    let executable_sources = catalog
        .list_local_executable_sources()
        .await
        .map_err(|_| SkillAuthoringDryRunError::CatalogReadFailed)?;
    let (available_tools, available_toolsets) =
        derive_available_tool_names_and_toolsets(&tool_specs);
    let configured_environment_variables = truth
        .package
        .readiness
        .required_environment_variables
        .iter()
        .filter(|name| std::env::var_os(name).is_some())
        .cloned()
        .collect();
    let environment = SkillRuntimeEnvironmentSnapshot {
        platform: std::env::consts::OS.to_owned(),
        available_tools,
        available_toolsets,
        configured_environment_variables,
        configured_config_keys: vec![],
    };
    let decision = evaluate_skill_package_attachment(
        truth.package.clone(),
        &environment,
        &SkillAttachmentPolicy::default(),
    );
    let check_blocked = matches!(truth.check.posture(), SkillAuthoringPosture::Blocked);
    let (simulation_posture, attachment_reasons, included) = if check_blocked {
        (
            SkillAuthoringSimulationPosture::Blocked,
            vec![SkillReasonCode::AuthoringDiagnosticsPresent],
            false,
        )
    } else {
        match decision {
            SkillAttachmentDecision::Attach(_) => {
                (SkillAuthoringSimulationPosture::Attachable, vec![], true)
            }
            SkillAttachmentDecision::Skip(skipped) => {
                let reason = attachment_reason(&skipped.reason_code);
                let posture = if skipped.reason_code == "blocked_scan" {
                    SkillAuthoringSimulationPosture::Blocked
                } else {
                    SkillAuthoringSimulationPosture::SetupNeeded
                };
                (posture, vec![reason], false)
            }
        }
    };
    let blocks = truth
        .package
        .context_blocks
        .iter()
        .map(|block| SkillAuthoringBlockSummaryInput {
            title: block.title.clone(),
            estimated_bytes: block.content.len() as u32,
            included,
            reason: if included {
                None
            } else {
                attachment_reasons.first().cloned()
            },
        })
        .collect();
    let rendered_blocks = if included {
        truth.package.context_blocks.clone()
    } else {
        vec![]
    };
    let index = build_skill_index_entries(vec![truth.package.clone()]);
    let projection = project_skill_authoring_render(&rendered_blocks, &index);
    let mut requirements = Vec::new();
    for name in &truth.package.conditions.requires_tools {
        let spec = tool_specs
            .iter()
            .find(|tool| tool.name.eq_ignore_ascii_case(name));
        requirements.push(SkillAuthoringRequirementInput {
            kind: if spec.is_some_and(|tool| matches!(tool.source, ToolSource::Mcp)) {
                SkillAuthoringRequirementKind::Mcp
            } else {
                SkillAuthoringRequirementKind::Tool
            },
            name: name.clone(),
            available: spec.is_some(),
        });
    }
    for name in &truth.package.conditions.requires_toolsets {
        requirements.push(SkillAuthoringRequirementInput {
            kind: SkillAuthoringRequirementKind::Toolset,
            name: name.clone(),
            available: environment
                .available_toolsets
                .iter()
                .any(|item| item.eq_ignore_ascii_case(name)),
        });
    }
    for name in &truth.package.readiness.required_environment_variables {
        requirements.push(SkillAuthoringRequirementInput {
            kind: SkillAuthoringRequirementKind::Environment,
            name: name.clone(),
            available: std::env::var_os(name).is_some(),
        });
    }
    for name in &truth.package.readiness.required_config_keys {
        requirements.push(SkillAuthoringRequirementInput {
            kind: SkillAuthoringRequirementKind::Config,
            name: name.clone(),
            available: false,
        });
    }
    let mut would_require = Vec::new();
    for source in executable_sources.iter().filter(|source| {
        source.source_kind == ExecutableSourceKind::SkillPackageLocal
            && source.source_id == truth.package.metadata.name
    }) {
        for tool in &source.tools {
            requirements.push(SkillAuthoringRequirementInput {
                kind: SkillAuthoringRequirementKind::Executable,
                name: tool.normalized_tool_name.clone(),
                available: false,
            });
            would_require.push(SkillAuthoringWouldRequireInput {
                kind: SkillAuthoringWouldRequireKind::Readiness,
                reason: SkillReasonCode::RequiredRuntimeMissing,
            });
            if tool.requires_approval_hint {
                would_require.push(SkillAuthoringWouldRequireInput {
                    kind: SkillAuthoringWouldRequireKind::Approval,
                    reason: SkillReasonCode::RequiredRuntimeMissing,
                });
            }
            if !tool.required_sandbox_capabilities.is_empty() {
                would_require.push(SkillAuthoringWouldRequireInput {
                    kind: SkillAuthoringWouldRequireKind::Sandbox,
                    reason: SkillReasonCode::RequiredRuntimeMissing,
                });
            }
            if tool.max_result_bytes.is_some() {
                would_require.push(SkillAuthoringWouldRequireInput {
                    kind: SkillAuthoringWouldRequireKind::Budget,
                    reason: SkillReasonCode::RequiredRuntimeMissing,
                });
            }
        }
    }
    let final_posture = if projection.budget_posture == SkillAuthoringBudgetPosture::ExceedsLimit {
        SkillAuthoringSimulationPosture::OverBudget
    } else {
        simulation_posture
    };
    build_skill_authoring_dry_run_snapshot(
        truth.check,
        final_posture,
        attachment_reasons,
        blocks,
        projection.rendered,
        projection.digest,
        projection.estimated_bytes,
        projection.estimated_tokens,
        projection.limit_bytes,
        projection.budget_posture,
        requirements,
        would_require,
    )
    .map_err(SkillAuthoringDryRunError::SnapshotRejected)
}

fn map_check_error(error: SkillAuthoringCheckError) -> SkillAuthoringDryRunError {
    match error {
        SkillAuthoringCheckError::Validation(error) => SkillAuthoringDryRunError::Validation(error),
        SkillAuthoringCheckError::NotFound { stable_name, .. } => {
            SkillAuthoringDryRunError::NotFound { stable_name }
        }
        SkillAuthoringCheckError::CatalogReadFailed(_) => {
            SkillAuthoringDryRunError::CatalogReadFailed
        }
        SkillAuthoringCheckError::SnapshotRejected(error) => {
            SkillAuthoringDryRunError::SnapshotRejected(error)
        }
    }
}
fn attachment_reason(code: &str) -> SkillReasonCode {
    match code {
        "blocked_scan" => SkillReasonCode::ScanBlocked,
        "missing_required_tool" | "missing_required_toolset" => {
            SkillReasonCode::RequiredToolMissing
        }
        "setup_needed" => SkillReasonCode::SetupRequired,
        _ => SkillReasonCode::Unknown(format!("skill.authoring.attachment.{code}")),
    }
}
