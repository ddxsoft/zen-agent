use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct WorkspaceSkillTargetPolicy {
    workspace_root: PathBuf,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSkillTargetPlan {
    skills_root: PathBuf,
    target_path: PathBuf,
    target_exists: bool,
}
impl WorkspaceSkillTargetPlan {
    pub fn skills_root(&self) -> &Path {
        &self.skills_root
    }
    pub fn target_path(&self) -> &Path {
        &self.target_path
    }
    pub fn target_exists(&self) -> bool {
        self.target_exists
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceSkillTargetPolicyError {
    InvalidName,
    WorkspaceMissing,
    WorkspaceNotDirectory,
    SkillsRootMissing,
    SkillsRootNotDirectory,
    ExistingAncestorEscapesRoot,
    ExistingAncestorNotDirectory,
    Io,
}
impl std::fmt::Display for WorkspaceSkillTargetPolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidName => "invalid workspace skill name",
            Self::WorkspaceMissing => "workspace is missing",
            Self::WorkspaceNotDirectory => "workspace is not a directory",
            Self::SkillsRootMissing => "workspace skills root is missing",
            Self::SkillsRootNotDirectory => "workspace skills root is not a directory",
            Self::ExistingAncestorEscapesRoot => "workspace skill target escapes skills root",
            Self::ExistingAncestorNotDirectory => {
                "workspace skill target ancestor is not a directory"
            }
            Self::Io => "workspace skill target inspection failed",
        })
    }
}
impl std::error::Error for WorkspaceSkillTargetPolicyError {}
impl WorkspaceSkillTargetPolicy {
    pub fn new(workspace_root: PathBuf) -> Self {
        Self { workspace_root }
    }
    pub fn plan(
        &self,
        name: &str,
    ) -> Result<WorkspaceSkillTargetPlan, WorkspaceSkillTargetPolicyError> {
        if !valid_name(name) {
            return Err(WorkspaceSkillTargetPolicyError::InvalidName);
        }
        let metadata = std::fs::metadata(&self.workspace_root).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                WorkspaceSkillTargetPolicyError::WorkspaceMissing
            } else {
                WorkspaceSkillTargetPolicyError::Io
            }
        })?;
        if !metadata.is_dir() {
            return Err(WorkspaceSkillTargetPolicyError::WorkspaceNotDirectory);
        }
        let workspace = self
            .workspace_root
            .canonicalize()
            .map_err(|_| WorkspaceSkillTargetPolicyError::Io)?;
        let skills_path = workspace.join("skills");
        let metadata = std::fs::metadata(&skills_path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                WorkspaceSkillTargetPolicyError::SkillsRootMissing
            } else {
                WorkspaceSkillTargetPolicyError::Io
            }
        })?;
        if !metadata.is_dir() {
            return Err(WorkspaceSkillTargetPolicyError::SkillsRootNotDirectory);
        }
        let skills_root = skills_path
            .canonicalize()
            .map_err(|_| WorkspaceSkillTargetPolicyError::Io)?;
        if !skills_root.starts_with(&workspace) {
            return Err(WorkspaceSkillTargetPolicyError::ExistingAncestorEscapesRoot);
        }
        let target_path = skills_root.join(name);
        let target_exists = std::fs::symlink_metadata(&target_path).is_ok();
        if target_exists {
            let canonical = target_path
                .canonicalize()
                .map_err(|_| WorkspaceSkillTargetPolicyError::Io)?;
            if !canonical.starts_with(&skills_root) {
                return Err(WorkspaceSkillTargetPolicyError::ExistingAncestorEscapesRoot);
            }
            let metadata =
                std::fs::metadata(&target_path).map_err(|_| WorkspaceSkillTargetPolicyError::Io)?;
            if !metadata.is_dir() {
                return Err(WorkspaceSkillTargetPolicyError::ExistingAncestorNotDirectory);
            }
        }
        Ok(WorkspaceSkillTargetPlan {
            skills_root,
            target_path,
            target_exists,
        })
    }
}
fn valid_name(value: &str) -> bool {
    let reserved = [".", "..", "con", "prn", "aux", "nul", "com1", "lpt1"];
    !value.is_empty()
        && value.len() <= 64
        && value == value.to_ascii_lowercase()
        && !reserved.contains(&value)
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
