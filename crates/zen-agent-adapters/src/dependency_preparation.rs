use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use zen_agent_domain::{
    DependencyManagerKind, DependencyPreparationCommandPreview, DependencyPreparationDeclaration,
    DependencyPreparationProposal, DependencyPreparationReasonCode, DependencyPreparationRunPolicy,
    DependencyPreparationSnapshot, DependencyReadinessState,
};

#[derive(Debug, Clone, Default)]
pub struct LocalDependencyPreparationInspector;

impl LocalDependencyPreparationInspector {
    pub fn new() -> Self {
        Self
    }

    pub fn inspect(
        &self,
        workspace_root: &Path,
        declaration: DependencyPreparationDeclaration,
    ) -> Result<DependencyPreparationSnapshot> {
        let manifest = safe_relative_path(&declaration.manifest_path_label)?;
        let manifest_exists = workspace_root.join(&manifest).is_file();
        let dependency_root_exists = declaration
            .dependency_root_label
            .as_deref()
            .map(safe_relative_path)
            .transpose()?
            .map(|path| workspace_root.join(path).exists())
            .unwrap_or(false);

        let (state, reason_code, operator_hint) = if !manifest_exists {
            (
                DependencyReadinessState::SetupNeeded,
                DependencyPreparationReasonCode::SetupNeeded,
                Some("Dependency manifest is missing.".to_owned()),
            )
        } else if dependency_root_exists {
            (
                DependencyReadinessState::Ready,
                DependencyPreparationReasonCode::Declared,
                None,
            )
        } else {
            (
                DependencyReadinessState::Missing,
                DependencyPreparationReasonCode::Missing,
                Some("Dependency install is missing; create a preparation proposal.".to_owned()),
            )
        };

        if let Some(lockfile) = &declaration.lockfile_path_label {
            safe_relative_path(lockfile)?;
        }

        Ok(DependencyPreparationSnapshot {
            manager: declaration.manager,
            state,
            reason_code,
            manifest_path_label: declaration.manifest_path_label,
            lockfile_path_label: declaration.lockfile_path_label,
            dependency_root_label: declaration.dependency_root_label,
            operator_hint,
        })
    }

    pub fn build_prepare_proposal(
        &self,
        snapshot: &DependencyPreparationSnapshot,
    ) -> Result<DependencyPreparationProposal> {
        if snapshot.state == DependencyReadinessState::Ready {
            return Err(anyhow!("dependency preparation is already ready"));
        }

        let command_preview = match snapshot.manager {
            DependencyManagerKind::Npm => DependencyPreparationCommandPreview {
                executable: "npm".to_owned(),
                args: vec!["install".to_owned()],
                working_dir_label: ".".to_owned(),
            },
            DependencyManagerKind::Pip => DependencyPreparationCommandPreview {
                executable: "pip".to_owned(),
                args: vec![
                    "install".to_owned(),
                    "-r".to_owned(),
                    snapshot.manifest_path_label.clone(),
                ],
                working_dir_label: ".".to_owned(),
            },
        };

        Ok(DependencyPreparationProposal {
            proposal_id: format!(
                "dependency-prepare-{}-{}",
                snapshot.manager.as_str(),
                snapshot.manifest_path_label.replace(['/', '\\'], "-")
            ),
            manager: snapshot.manager,
            state: DependencyReadinessState::ProposalReady,
            reason_code: DependencyPreparationReasonCode::ProposalReady,
            command_preview,
            workspace_impact_summary: format!(
                "Would prepare {} dependencies declared by {}.",
                snapshot.manager.as_str(),
                snapshot.manifest_path_label
            ),
            required_sandbox_capabilities: vec![
                "local_process".to_owned(),
                "workspace_write".to_owned(),
            ],
            requires_approval: true,
            run_policy: DependencyPreparationRunPolicy::Disabled,
            review_decision: None,
        })
    }
}

fn safe_relative_path(label: &str) -> Result<PathBuf> {
    if label.trim().is_empty()
        || label.contains('\\')
        || label.contains(':')
        || label.starts_with('/')
        || label.to_ascii_lowercase().contains("secret")
        || label.to_ascii_lowercase().contains("token")
    {
        return Err(anyhow!("dependency path label is not allowed"));
    }
    let path = PathBuf::from(label);
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(anyhow!(
            "dependency path label must be relative and traversal-free"
        ));
    }
    Ok(path)
}
