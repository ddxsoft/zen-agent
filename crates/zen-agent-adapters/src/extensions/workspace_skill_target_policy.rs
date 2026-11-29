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
    skills_root_exists: bool,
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
    pub fn skills_root_exists(&self) -> bool {
        self.skills_root_exists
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
        let (skills_root, skills_root_exists) = match std::fs::metadata(&skills_path) {
            Ok(metadata) => {
                if !metadata.is_dir() {
                    return Err(WorkspaceSkillTargetPolicyError::SkillsRootNotDirectory);
                }
                let canonical = skills_path
                    .canonicalize()
                    .map_err(|_| WorkspaceSkillTargetPolicyError::Io)?;
                if !canonical.starts_with(&workspace) {
                    return Err(WorkspaceSkillTargetPolicyError::ExistingAncestorEscapesRoot);
                }
                (canonical, true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (skills_path, false),
            Err(_) => return Err(WorkspaceSkillTargetPolicyError::Io),
        };
        let target_path = skills_root.join(name);
        let target_exists = match std::fs::symlink_metadata(&target_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(WorkspaceSkillTargetPolicyError::ExistingAncestorEscapesRoot);
                }
                let canonical = target_path
                    .canonicalize()
                    .map_err(|_| WorkspaceSkillTargetPolicyError::Io)?;
                if !canonical.starts_with(&skills_root) {
                    return Err(WorkspaceSkillTargetPolicyError::ExistingAncestorEscapesRoot);
                }
                true
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Err(WorkspaceSkillTargetPolicyError::Io),
        };
        Ok(WorkspaceSkillTargetPlan {
            skills_root,
            target_path,
            target_exists,
            skills_root_exists,
        })
    }
}
fn reserved_name(value: &str) -> bool {
    matches!(value, "." | ".." | "con" | "prn" | "aux" | "nul")
        || (value.len() == 4
            && (value.starts_with("com") || value.starts_with("lpt"))
            && matches!(value.as_bytes()[3], b'1'..=b'9'))
}
fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value == value.to_ascii_lowercase()
        && !reserved_name(value)
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
