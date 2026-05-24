use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    CoderBudgetDecision, CoderChangedFileSummary, CoderDiffPreview, CoderMutationOutcome,
    CoderMutationPreview, CoderMutationReasonCode, CoderMutationStatus, CoderRollbackHint,
    CoderRollbackHintKind, CoderToolKind, WorkspacePathSafetyDecision, WorkspacePathSafetyState,
};

const MAX_EDIT_FILE_BYTES: usize = 256 * 1024;
const MAX_EDIT_PREVIEW_BYTES: u64 = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NativeFsEditInput {
    pub path: String,
    pub old_text: String,
    pub new_text: String,
    pub expected_hash: Option<String>,
    #[serde(default)]
    pub create_if_missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFsEditPreviewRecord {
    pub preview: CoderMutationPreview,
    pub target_path: PathBuf,
    pub before_content: String,
    pub after_content: String,
    pub before_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFsEditApplyContext {
    pub input: NativeFsEditInput,
    pub approval_id: Option<String>,
}

pub fn preview_native_fs_edit(
    workspace_root: &Path,
    input: NativeFsEditInput,
) -> Result<NativeFsEditPreviewRecord> {
    let root = canonical_workspace_root(workspace_root)?;
    let safety = classify_edit_path(&root, &input.path);
    if safety.state != WorkspacePathSafetyState::InsideWorkspace {
        return Err(anyhow!(safety
            .reason_code
            .unwrap_or(CoderMutationReasonCode::FsPreviewFailed)
            .as_str()));
    }
    let target_path = root.join(normalize_relative_path(&input.path)?);
    let target_path = canonicalize_existing_parent_path(&root, &target_path)?;
    let current_exists = target_path.exists();
    if current_exists && target_path.is_dir() {
        return Err(anyhow!("path is a directory"));
    }

    let before_content = if current_exists {
        let bytes = fs::read(&target_path)?;
        if bytes.len() > MAX_EDIT_FILE_BYTES {
            return Err(anyhow!("edit target exceeds byte limit"));
        }
        String::from_utf8(bytes)?
    } else if input.create_if_missing {
        String::new()
    } else {
        return Err(anyhow!("edit target does not exist"));
    };
    let before_hash = sha256_hash(&before_content);
    if let Some(expected_hash) = input.expected_hash.as_deref() {
        if expected_hash != before_hash {
            return Err(anyhow!(CoderMutationReasonCode::FsEditStaleContent.as_str()));
        }
    }

    let after_content = apply_exact_text_edit(&before_content, &input)?;
    let changed = changed_summary(
        &input.path,
        &before_content,
        &after_content,
        Some(&before_hash),
    );
    let rollback_hint = rollback_hint(&input.path, &before_hash);
    let preview = CoderMutationPreview {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        workspace_root: root.to_string_lossy().to_string(),
        status: CoderMutationStatus::ApprovalRequired,
        approval_required: true,
        path_safety: vec![WorkspacePathSafetyDecision {
            canonical_path: Some(target_path.to_string_lossy().to_string()),
            ..safety
        }],
        diff: CoderDiffPreview {
            tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
            summary: diff_summary(&input.path, &before_content, &after_content),
            changed_files: vec![changed],
            truncated: false,
            original_bytes: before_content.len() as u64,
            preview_bytes: after_content.len().min(MAX_EDIT_PREVIEW_BYTES as usize) as u64,
        },
        budget: CoderBudgetDecision {
            allowed: true,
            max_changed_files: 1,
            max_patch_bytes: MAX_EDIT_PREVIEW_BYTES,
            reason_code: None,
        },
        rollback_hint: Some(rollback_hint),
        reason_codes: vec![
            CoderMutationReasonCode::FsPreviewRequired,
            CoderMutationReasonCode::FsRollbackHintCreated,
        ],
    };

    Ok(NativeFsEditPreviewRecord {
        preview,
        target_path,
        before_content,
        after_content,
        before_hash,
    })
}

pub fn apply_native_fs_edit(
    workspace_root: &Path,
    context: NativeFsEditApplyContext,
) -> Result<CoderMutationOutcome> {
    let preview = preview_native_fs_edit(workspace_root, context.input)?;
    if let Some(parent) = preview.target_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&preview.target_path, preview.after_content.as_bytes())?;
    let after_hash = sha256_hash(&preview.after_content);
    let changed_file = CoderChangedFileSummary {
        after_hash: Some(after_hash),
        ..preview.preview.diff.changed_files[0].clone()
    };

    Ok(CoderMutationOutcome {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        status: CoderMutationStatus::Applied,
        changed_files: vec![changed_file],
        approval_id: context.approval_id,
        rollback_hint: preview.preview.rollback_hint,
        reason_code: Some(CoderMutationReasonCode::FsApplySucceeded),
        message: "structured edit applied".to_owned(),
    })
}

pub fn failed_edit_outcome(
    reason_code: CoderMutationReasonCode,
    message: String,
) -> CoderMutationOutcome {
    CoderMutationOutcome {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        status: CoderMutationStatus::Failed,
        changed_files: Vec::new(),
        approval_id: None,
        rollback_hint: None,
        reason_code: Some(reason_code),
        message,
    }
}

fn classify_edit_path(root: &Path, path: &str) -> WorkspacePathSafetyDecision {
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

fn canonical_workspace_root(workspace_root: &Path) -> Result<PathBuf> {
    workspace_root
        .canonicalize()
        .map_err(|error| anyhow!("workspace root unavailable: {error}"))
}

fn normalize_relative_path(path: &str) -> Result<PathBuf> {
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

fn canonicalize_existing_parent_path(root: &Path, target_path: &Path) -> Result<PathBuf> {
    if target_path.exists() {
        let canonical = target_path.canonicalize()?;
        if !canonical.starts_with(root) {
            return Err(anyhow!(
                CoderMutationReasonCode::FsPathSymlinkEscape.as_str()
            ));
        }
        return Ok(canonical);
    }

    let parent = target_path
        .parent()
        .ok_or_else(|| anyhow!("target path has no parent"))?;
    let existing_parent = nearest_existing_parent(parent)?;
    let canonical_parent = existing_parent.canonicalize()?;
    if !canonical_parent.starts_with(root) {
        return Err(anyhow!(
            CoderMutationReasonCode::FsPathSymlinkEscape.as_str()
        ));
    }
    Ok(target_path.to_path_buf())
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

fn apply_exact_text_edit(before_content: &str, input: &NativeFsEditInput) -> Result<String> {
    if input.create_if_missing && before_content.is_empty() && input.old_text.is_empty() {
        return Ok(input.new_text.clone());
    }
    if input.old_text.is_empty() {
        return Err(anyhow!(
            CoderMutationReasonCode::FsEditInvalidRequest.as_str()
        ));
    }
    let count = before_content.matches(&input.old_text).count();
    match count {
        0 => Err(anyhow!(
            CoderMutationReasonCode::FsEditOldTextNotFound.as_str()
        )),
        1 => Ok(before_content.replacen(&input.old_text, &input.new_text, 1)),
        _ => Err(anyhow!(
            CoderMutationReasonCode::FsEditOldTextAmbiguous.as_str()
        )),
    }
}

fn changed_summary(
    path: &str,
    before_content: &str,
    after_content: &str,
    before_hash: Option<&str>,
) -> CoderChangedFileSummary {
    let changed_lines = line_count_delta(before_content, after_content)
        .unsigned_abs()
        .max(1);
    let changed_bytes = before_content.len().abs_diff(after_content.len()).max(1) as u64;
    CoderChangedFileSummary {
        path: path.replace('\\', "/"),
        before_hash: before_hash.map(ToOwned::to_owned),
        after_hash: None,
        changed_lines,
        changed_bytes,
    }
}

fn line_count_delta(before_content: &str, after_content: &str) -> i32 {
    after_content.lines().count() as i32 - before_content.lines().count() as i32
}

fn diff_summary(path: &str, before_content: &str, after_content: &str) -> String {
    format!(
        "{}: {} bytes -> {} bytes, line_delta={}",
        path.replace('\\', "/"),
        before_content.len(),
        after_content.len(),
        line_count_delta(before_content, after_content)
    )
}

fn rollback_hint(path: &str, before_hash: &str) -> CoderRollbackHint {
    CoderRollbackHint {
        kind: CoderRollbackHintKind::RestorePreviousContent,
        message: format!("restore {} to {}", path.replace('\\', "/"), before_hash),
        before_hashes: BTreeMap::from([(path.replace('\\', "/"), before_hash.to_owned())]),
    }
}

fn sha256_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}
