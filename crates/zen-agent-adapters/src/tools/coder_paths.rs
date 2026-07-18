use std::path::{Path, PathBuf};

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
    } else if is_sensitive_workspace_path(&normalized) {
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
    workspace_root
        .canonicalize()
        .map_err(|error| anyhow!("workspace root unavailable: {error}"))
}

pub(crate) fn resolve_authorized_path(
    authorization_root: &Path,
    working_directory: &Path,
    input: &Path,
    allow_missing_leaf: bool,
) -> Result<PathBuf> {
    let authorization_root = canonical_workspace_root(authorization_root)?;
    let working_directory = working_directory
        .canonicalize()
        .map_err(|error| anyhow!("working directory unavailable: {error}"))?;
    if !working_directory.starts_with(&authorization_root) {
        return Err(anyhow!("workspace boundary violation"));
    }
    let target = if input.is_absolute() {
        input.to_path_buf()
    } else {
        working_directory.join(input)
    };

    if target.exists() {
        let canonical = target.canonicalize()?;
        if !canonical.starts_with(&authorization_root) {
            return Err(anyhow!("workspace boundary violation"));
        }
        return Ok(canonical);
    }

    let existing_parent = nearest_existing_parent(&target)?;
    let canonical_parent = existing_parent.canonicalize()?;
    if !canonical_parent.starts_with(&authorization_root) {
        return Err(anyhow!("workspace boundary violation"));
    }
    if !allow_missing_leaf {
        return target.canonicalize().map_err(Into::into);
    }
    let missing_suffix = target
        .strip_prefix(&existing_parent)
        .map_err(|_| anyhow!("workspace boundary violation"))?;
    Ok(canonical_parent.join(missing_suffix))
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

fn nearest_existing_parent(path: &Path) -> Result<PathBuf> {
    let mut current = Some(path.to_path_buf());
    while let Some(candidate) = current {
        if candidate.exists() {
            return Ok(candidate);
        }
        current = candidate.parent().map(Path::to_path_buf);
    }
    Err(anyhow!("workspace boundary violation"))
}

fn is_sensitive_workspace_path(normalized_path: &str) -> bool {
    let lower = normalized_path.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(lower.as_str());
    lower == ".env"
        || lower.starts_with(".env.")
        || lower.starts_with(".ssh/")
        || lower.contains("/.ssh/")
        || matches!(
            file_name,
            "id_rsa" | "id_ed25519" | "credentials" | "credentials.json" | "token"
        )
        || file_name.starts_with("secrets.")
}
