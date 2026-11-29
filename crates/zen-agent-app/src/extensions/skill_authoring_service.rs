use std::path::PathBuf;
use std::sync::Arc;

use zen_agent_adapters::WorkspaceSkillTargetPolicy;
use zen_agent_domain::{SkillActionReasonCode, SkillReasonCode};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageWriteError, SkillPackageWriteRequest, SkillPackageWriterPort,
    ToolRegistryPort, ToolSpecQuery,
};

use super::skill_authoring::{
    build_skill_authoring_create_snapshot, validate_check_skill_package_request,
    validate_create_skill_package_request, validate_dry_run_skill_package_request,
    CheckSkillPackageRequest, CreateSkillPackageRequest, DryRunSkillPackageRequest,
    SkillAuthoringCreateSnapshot, SkillAuthoringDryRunSnapshot, SkillAuthoringSnapshotSafetyError,
    SkillAuthoringValidationError,
};
use super::skill_authoring_check::{check_skill_package_fresh, SkillAuthoringCheckError};
use super::skill_authoring_dry_run::{dry_run_skill_package_fresh, SkillAuthoringDryRunError};
use super::skill_authoring_template::render_skill_package_template;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillAuthoringCreateError {
    Validation(SkillAuthoringValidationError),
    InvalidTarget { stable_name: String },
    AlreadyExists { stable_name: String },
    PublishFailed { stable_name: String },
    SnapshotRejected(SkillAuthoringSnapshotSafetyError),
}

impl std::fmt::Display for SkillAuthoringCreateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Validation(error) => write!(f, "skill authoring request is invalid: {error}"),
            Self::InvalidTarget { stable_name } => {
                write!(f, "skill package target is invalid: {stable_name}")
            }
            Self::AlreadyExists { stable_name } => {
                write!(f, "skill package already exists: {stable_name}")
            }
            Self::PublishFailed { stable_name } => {
                write!(f, "skill package publish failed: {stable_name}")
            }
            Self::SnapshotRejected(error) => {
                write!(f, "skill authoring create snapshot rejected: {error}")
            }
        }
    }
}

impl std::error::Error for SkillAuthoringCreateError {}

#[derive(Clone)]
pub struct SkillAuthoringService {
    workspace_root: PathBuf,
    writer: Arc<dyn SkillPackageWriterPort>,
    catalog: Arc<dyn ExtensionCatalogPort>,
    tools: Arc<dyn ToolRegistryPort>,
}

impl SkillAuthoringService {
    pub fn new(
        workspace_root: PathBuf,
        writer: Arc<dyn SkillPackageWriterPort>,
        catalog: Arc<dyn ExtensionCatalogPort>,
    ) -> Self {
        Self::new_with_tools(
            workspace_root,
            writer,
            catalog,
            Arc::new(EmptyAuthoringToolRegistry),
        )
    }

    pub fn new_with_tools(
        workspace_root: PathBuf,
        writer: Arc<dyn SkillPackageWriterPort>,
        catalog: Arc<dyn ExtensionCatalogPort>,
        tools: Arc<dyn ToolRegistryPort>,
    ) -> Self {
        Self {
            workspace_root,
            writer,
            catalog,
            tools,
        }
    }

    pub async fn create_skill_package(
        &self,
        request: CreateSkillPackageRequest,
    ) -> Result<SkillAuthoringCreateSnapshot, SkillAuthoringCreateError> {
        let request = validate_create_skill_package_request(request)
            .map_err(SkillAuthoringCreateError::Validation)?;
        let stable_name = request.name().to_owned();
        let plan = WorkspaceSkillTargetPolicy::new(self.workspace_root.clone())
            .plan(request.name())
            .map_err(|_| SkillAuthoringCreateError::InvalidTarget {
                stable_name: stable_name.clone(),
            })?;
        if plan.target_exists() {
            return Err(SkillAuthoringCreateError::AlreadyExists { stable_name });
        }

        let receipt = self
            .writer
            .create_new(SkillPackageWriteRequest {
                workspace_root: self.workspace_root.clone(),
                name: request.name().to_owned(),
                skill_md: render_skill_package_template(&request),
            })
            .await
            .map_err(|error| map_write_error(error, &stable_name))?;

        let check_request = validate_check_skill_package_request(CheckSkillPackageRequest {
            workspace_id: request.workspace_id().to_owned(),
            name: request.name().to_owned(),
        })
        .map_err(SkillAuthoringCreateError::Validation)?;
        let check = check_skill_package_fresh(self.catalog.clone(), check_request).await;
        match check {
            Ok(check) => {
                let blocked = matches!(
                    check.posture(),
                    zen_agent_domain::SkillAuthoringPosture::Blocked
                );
                build_skill_authoring_create_snapshot(
                    request.workspace_id().to_owned(),
                    request.name().to_owned(),
                    receipt.relative_package_path,
                    if blocked {
                        zen_agent_domain::SkillAuthoringPosture::CreatedButValidationFailed
                    } else {
                        zen_agent_domain::SkillAuthoringPosture::Created
                    },
                    Some(check),
                    if blocked {
                        Some(SkillReasonCode::AuthoringDiagnosticsPresent)
                    } else {
                        None
                    },
                    SkillActionReasonCode::CheckSkillPackage,
                )
                .map_err(SkillAuthoringCreateError::SnapshotRejected)
            }
            Err(_) => build_skill_authoring_create_snapshot(
                request.workspace_id().to_owned(),
                request.name().to_owned(),
                receipt.relative_package_path,
                zen_agent_domain::SkillAuthoringPosture::CreatedButValidationFailed,
                None,
                Some(SkillReasonCode::AuthoringValidationFailed),
                SkillActionReasonCode::CheckSkillPackage,
            )
            .map_err(SkillAuthoringCreateError::SnapshotRejected),
        }
    }

    pub async fn dry_run_skill_package(
        &self,
        request: DryRunSkillPackageRequest,
    ) -> Result<SkillAuthoringDryRunSnapshot, SkillAuthoringDryRunError> {
        let request = validate_dry_run_skill_package_request(request)
            .map_err(SkillAuthoringDryRunError::Validation)?;
        dry_run_skill_package_fresh(self.catalog.clone(), self.tools.clone(), request).await
    }
    pub async fn check_skill_package(
        &self,
        request: CheckSkillPackageRequest,
    ) -> Result<super::skill_authoring::SkillAuthoringCheckSnapshot, SkillAuthoringCheckError> {
        let request = validate_check_skill_package_request(request)
            .map_err(SkillAuthoringCheckError::Validation)?;
        check_skill_package_fresh(self.catalog.clone(), request).await
    }
}

fn map_write_error(error: SkillPackageWriteError, stable_name: &str) -> SkillAuthoringCreateError {
    match error {
        SkillPackageWriteError::InvalidTarget => SkillAuthoringCreateError::InvalidTarget {
            stable_name: stable_name.to_owned(),
        },
        SkillPackageWriteError::AlreadyExists => SkillAuthoringCreateError::AlreadyExists {
            stable_name: stable_name.to_owned(),
        },
        SkillPackageWriteError::PublishFailed => SkillAuthoringCreateError::PublishFailed {
            stable_name: stable_name.to_owned(),
        },
    }
}

struct EmptyAuthoringToolRegistry;
#[async_trait::async_trait]
impl ToolRegistryPort for EmptyAuthoringToolRegistry {
    async fn list_tools(
        &self,
        _query: ToolSpecQuery,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        Ok(vec![])
    }
    async fn get_tool(
        &self,
        _tool_name: &str,
    ) -> anyhow::Result<Option<zen_agent_domain::ToolSpec>> {
        Ok(None)
    }
}
