use async_trait::async_trait;
use std::io::Write;
use std::path::{Path, PathBuf};
use zen_agent_ports::{
    SkillPackageWriteError, SkillPackageWriteReceipt, SkillPackageWriteRequest,
    SkillPackageWriterPort,
};

use super::{WorkspaceSkillTargetPolicy, WorkspaceSkillTargetPolicyError};

const STAGING_PREFIX: &str = ".zen-agent-authoring-";

#[derive(Debug, Clone, Default)]
pub struct FilesystemSkillPackageWriter {
    fail_before_publish: bool,
}

impl FilesystemSkillPackageWriter {
    #[doc(hidden)]
    pub fn with_fail_before_publish_for_test() -> Self {
        Self {
            fail_before_publish: true,
        }
    }
}

#[async_trait]
impl SkillPackageWriterPort for FilesystemSkillPackageWriter {
    async fn create_new(
        &self,
        request: SkillPackageWriteRequest,
    ) -> Result<SkillPackageWriteReceipt, SkillPackageWriteError> {
        let fail_before_publish = self.fail_before_publish;
        tokio::task::spawn_blocking(move || publish_create_new(request, fail_before_publish))
            .await
            .map_err(|_| SkillPackageWriteError::PublishFailed)?
    }
}

fn publish_create_new(
    request: SkillPackageWriteRequest,
    fail_before_publish: bool,
) -> Result<SkillPackageWriteReceipt, SkillPackageWriteError> {
    let policy = WorkspaceSkillTargetPolicy::new(request.workspace_root.clone());
    let initial_plan = policy
        .plan(&request.name)
        .map_err(map_policy_error_to_write_error)?;
    if initial_plan.target_exists() {
        return Err(SkillPackageWriteError::AlreadyExists);
    }

    if !initial_plan.skills_root_exists() {
        match std::fs::create_dir(initial_plan.skills_root()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(SkillPackageWriteError::PublishFailed),
        }
    }

    let plan = policy
        .plan(&request.name)
        .map_err(map_policy_error_to_write_error)?;
    if plan.target_exists() {
        return Err(SkillPackageWriteError::AlreadyExists);
    }

    let skills_root = plan
        .skills_root()
        .canonicalize()
        .map_err(|_| SkillPackageWriteError::InvalidTarget)?;
    let target_path = skills_root.join(&request.name);
    if std::fs::symlink_metadata(&target_path).is_ok() {
        return Err(SkillPackageWriteError::AlreadyExists);
    }

    let staging = create_staging_dir(&skills_root)?;
    let cleanup = StagingCleanup::new(skills_root.clone(), staging.clone())?;
    let publish_result = write_and_publish(
        &staging,
        &target_path,
        &request.skill_md,
        fail_before_publish,
    );

    match publish_result {
        Ok(()) => {
            cleanup.disarm();
            Ok(SkillPackageWriteReceipt {
                relative_package_path: format!("skills/{}", request.name),
            })
        }
        Err(error) => {
            let _ = cleanup.cleanup_now();
            if std::fs::symlink_metadata(&target_path).is_ok() {
                Err(SkillPackageWriteError::AlreadyExists)
            } else {
                Err(error)
            }
        }
    }
}

fn write_and_publish(
    staging: &Path,
    target_path: &Path,
    skill_md: &[u8],
    fail_before_publish: bool,
) -> Result<(), SkillPackageWriteError> {
    let skill_md_path = staging.join("SKILL.md");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&skill_md_path)
        .map_err(|_| SkillPackageWriteError::PublishFailed)?;
    file.write_all(skill_md)
        .map_err(|_| SkillPackageWriteError::PublishFailed)?;
    file.sync_all()
        .map_err(|_| SkillPackageWriteError::PublishFailed)?;
    drop(file);

    if fail_before_publish {
        return Err(SkillPackageWriteError::PublishFailed);
    }

    std::fs::rename(staging, target_path).map_err(|_| SkillPackageWriteError::PublishFailed)
}

fn create_staging_dir(skills_root: &Path) -> Result<PathBuf, SkillPackageWriteError> {
    for _ in 0..8 {
        let leaf = format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4());
        let staging = skills_root.join(leaf);
        match std::fs::create_dir(&staging) {
            Ok(()) => return Ok(staging),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(SkillPackageWriteError::PublishFailed),
        }
    }
    Err(SkillPackageWriteError::PublishFailed)
}

fn map_policy_error_to_write_error(
    error: WorkspaceSkillTargetPolicyError,
) -> SkillPackageWriteError {
    match error {
        WorkspaceSkillTargetPolicyError::InvalidName
        | WorkspaceSkillTargetPolicyError::WorkspaceMissing
        | WorkspaceSkillTargetPolicyError::WorkspaceNotDirectory
        | WorkspaceSkillTargetPolicyError::SkillsRootMissing
        | WorkspaceSkillTargetPolicyError::SkillsRootNotDirectory
        | WorkspaceSkillTargetPolicyError::ExistingAncestorEscapesRoot
        | WorkspaceSkillTargetPolicyError::ExistingAncestorNotDirectory => {
            SkillPackageWriteError::InvalidTarget
        }
        WorkspaceSkillTargetPolicyError::Io => SkillPackageWriteError::PublishFailed,
    }
}

struct StagingCleanup {
    skills_root: PathBuf,
    staging_leaf: String,
    staging: PathBuf,
    active: std::sync::atomic::AtomicBool,
}

impl StagingCleanup {
    fn new(skills_root: PathBuf, staging: PathBuf) -> Result<Self, SkillPackageWriteError> {
        let staging_leaf = staging
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or(SkillPackageWriteError::InvalidTarget)?
            .to_owned();
        if !staging_leaf.starts_with(STAGING_PREFIX)
            || staging.parent() != Some(skills_root.as_path())
        {
            return Err(SkillPackageWriteError::InvalidTarget);
        }
        Ok(Self {
            skills_root,
            staging_leaf,
            staging,
            active: std::sync::atomic::AtomicBool::new(true),
        })
    }

    fn disarm(&self) {
        self.active
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    fn cleanup_now(&self) -> std::io::Result<()> {
        if self.active.swap(false, std::sync::atomic::Ordering::SeqCst) {
            if self.staging_leaf.starts_with(STAGING_PREFIX)
                && self.staging.parent() == Some(self.skills_root.as_path())
            {
                std::fs::remove_dir_all(&self.staging)?;
            }
        }
        Ok(())
    }
}

impl Drop for StagingCleanup {
    fn drop(&mut self) {
        let _ = self.cleanup_now();
    }
}
