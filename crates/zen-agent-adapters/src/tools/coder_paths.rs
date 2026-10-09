use std::path::{Path, PathBuf};

use crate::filesystem_access::bounded_io::read_capped_bytes;
use crate::filesystem_access::path_policy::{is_sensitive_path, validate_path_syntax};
use crate::filesystem_access::{
    handles::{FileObservation, PinnedWorkspace},
    FileAccessError,
};
use anyhow::{anyhow, Result};
use zen_agent_domain::{
    CoderMutationReasonCode, WorkspacePathSafetyDecision, WorkspacePathSafetyState,
};

pub(crate) fn classify_workspace_mutation_path(
    root: &Path,
    path: &str,
) -> WorkspacePathSafetyDecision {
    let normalized = path.replace('\\', "/");
    let reason_code = if normalized.trim().is_empty() {
        Some(CoderMutationReasonCode::FsEditInvalidRequest)
    } else if Path::new(path).is_absolute() || normalized.split('/').any(|part| part == "..") {
        Some(CoderMutationReasonCode::FsPathOutsideWorkspace)
    } else if is_sensitive_path(Path::new(&normalized))
        || validate_path_syntax(Path::new(path)).is_err()
    {
        Some(CoderMutationReasonCode::FsPathSensitive)
    } else {
        None
    };
    let state = match reason_code {
        Some(CoderMutationReasonCode::FsPathOutsideWorkspace) => {
            WorkspacePathSafetyState::OutsideWorkspace
        }
        Some(CoderMutationReasonCode::FsPathSensitive) => WorkspacePathSafetyState::SensitivePath,
        Some(_) => WorkspacePathSafetyState::NotChecked,
        None => WorkspacePathSafetyState::InsideWorkspace,
    };
    let canonical_path = if state == WorkspacePathSafetyState::InsideWorkspace {
        normalize_relative_path(path)
            .ok()
            .map(|relative| root.join(relative).to_string_lossy().to_string())
    } else {
        None
    };
    WorkspacePathSafetyDecision {
        path: normalized,
        canonical_path,
        state,
        reason_code,
    }
}

pub(crate) fn canonical_workspace_root(workspace_root: &Path) -> Result<PathBuf> {
    Ok(PinnedWorkspace::open(workspace_root)?.root().to_path_buf())
}

pub(crate) fn resolve_authorized_path(
    authorization_root: &Path,
    working_directory: &Path,
    input: &Path,
    allow_missing_leaf: bool,
) -> Result<PathBuf> {
    let workspace = PinnedWorkspace::open(authorization_root)?;
    let target = workspace.resolve(working_directory, input)?;
    if target != workspace.root() {
        let parent = workspace.pin_parent(working_directory, input, allow_missing_leaf)?;
        parent.verify_location()?;
        if !allow_missing_leaf {
            let metadata = std::fs::symlink_metadata(&target)?;
            if crate::filesystem_access::handles::is_link_or_reparse(&metadata) {
                return Err(FileAccessError::LinkOrReparse.into());
            }
            if metadata.is_dir() {
                let _guard =
                    workspace.open_directory_relative(target.strip_prefix(workspace.root())?)?;
            } else {
                workspace
                    .open_regular(working_directory, input)?
                    .verify_unchanged()?;
            }
        }
    }
    Ok(target)
}

pub(crate) fn mutation_access_error(error: FileAccessError) -> anyhow::Error {
    match error {
        FileAccessError::SensitivePath => {
            anyhow!(CoderMutationReasonCode::FsPathSensitive.as_str())
        }
        FileAccessError::OutsideRoot => {
            anyhow!(CoderMutationReasonCode::FsPathOutsideWorkspace.as_str())
        }
        FileAccessError::LinkOrReparse => {
            anyhow!(CoderMutationReasonCode::FsPathSymlinkEscape.as_str())
        }
        error => anyhow::Error::new(error),
    }
}

pub(crate) fn read_mutation_target(
    root: &Path,
    cwd: &Path,
    path: &Path,
    allow_missing: bool,
    max_bytes: usize,
) -> Result<(String, Option<FileObservation>)> {
    let workspace = PinnedWorkspace::open(root).map_err(mutation_access_error)?;
    let parent = workspace
        .pin_parent(cwd, path, allow_missing)
        .map_err(mutation_access_error)?;
    if let Ok(metadata) = std::fs::symlink_metadata(parent.target()) {
        if metadata.len() > max_bytes as u64 {
            return Err(anyhow!("edit target exceeds byte limit"));
        }
    }
    let mut opened = match parent.open_existing(false) {
        Ok(opened) => opened,
        Err(FileAccessError::Io(error))
            if allow_missing && error.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok((String::new(), None))
        }
        Err(error) => return Err(mutation_access_error(error)),
    };
    let observation = opened.observation().clone();
    let bytes = read_capped_bytes(opened.file_mut(), max_bytes as u64)?;
    opened.verify_unchanged().map_err(mutation_access_error)?;
    if bytes.len() > max_bytes {
        return Err(anyhow!("edit target exceeds byte limit"));
    }
    Ok((String::from_utf8(bytes)?, Some(observation)))
}

pub(crate) fn normalize_relative_path(path: &str) -> Result<PathBuf> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("path is required"));
    }
    let path = Path::new(trimmed);
    if path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(anyhow!(
            CoderMutationReasonCode::FsPathOutsideWorkspace.as_str()
        ));
    }
    Ok(path.to_path_buf())
}
