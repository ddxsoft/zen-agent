use std::path::PathBuf;
use std::sync::Arc;

use zen_agent_adapters::WorkspaceSkillTargetPolicy;
use zen_agent_domain::{SkillActionReasonCode, SkillReasonCode};
use zen_agent_ports::{
    ExtensionCatalogPort, SkillPackageWriteError, SkillPackageWriteRequest, SkillPackageWriterPort,
};

use super::skill_authoring::{
    build_skill_authoring_create_snapshot, validate_check_skill_package_request,
    validate_create_skill_package_request, CheckSkillPackageRequest, CreateSkillPackageRequest,
    SkillAuthoringCreateSnapshot, SkillAuthoringSnapshotSafetyError, SkillAuthoringValidationError,
};
use super::skill_authoring_check::{check_skill_package_fresh, SkillAuthoringCheckError};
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
}

impl SkillAuthoringService {
    pub fn new(
        workspace_root: PathBuf,
        writer: Arc<dyn SkillPackageWriterPort>,
        catalog: Arc<dyn ExtensionCatalogPort>,
    ) -> Self {
        Self {
            workspace_root,
            writer,
            catalog,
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
            Ok(check) => build_skill_authoring_create_snapshot(
                request.workspace_id().to_owned(),
                request.name().to_owned(),
                receipt.relative_package_path,
                zen_agent_domain::SkillAuthoringPosture::Created,
                Some(check),
                None,
                SkillActionReasonCode::CheckSkillPackage,
            )
            .map_err(SkillAuthoringCreateError::SnapshotRejected),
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

    pub async fn check_skill_package(
        &self,
        request: CheckSkillPackageRequest,
    ) -> Result<super::skill_authoring::SkillAuthoringCheckSnapshot, SkillAuthoringCheckError> {
        let request = validate_check_skill_package_request(request).map_err(|error| {
            SkillAuthoringCheckError::CatalogReadFailed(format!("invalid request: {error}"))
        })?;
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
