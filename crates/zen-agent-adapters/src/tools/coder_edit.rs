use crate::filesystem_access::bounded_io::read_capped_bytes;
use crate::filesystem_access::handles::{FileObservation, PinnedWorkspace};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    CoderBudgetDecision, CoderChangedFileSummary, CoderDiffPreview, CoderMutationOutcome,
    CoderMutationPreview, CoderMutationReasonCode, CoderMutationStatus, CoderRollbackHint,
    CoderRollbackHintKind, CoderToolKind, WorkspacePathSafetyDecision, WorkspacePathSafetyState,
};

use super::coder_paths::{
    canonical_workspace_root, classify_workspace_mutation_path, mutation_access_error,
    read_mutation_target, resolve_authorized_path,
};

const MAX_EDIT_FILE_BYTES: usize = 256 * 1024;
const MAX_EDIT_PREVIEW_BYTES: u64 = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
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
    pub(crate) file_observation: Option<FileObservation>,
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
    preview_native_fs_edit_in_directory(workspace_root, workspace_root, input)
}

pub(crate) fn preview_native_fs_edit_in_directory(
    authorization_root: &Path,
    working_directory: &Path,
    input: NativeFsEditInput,
) -> Result<NativeFsEditPreviewRecord> {
    let root = canonical_workspace_root(authorization_root)?;
    let mut safety = classify_workspace_mutation_path(working_directory, &input.path);
    if matches!(
        safety.reason_code,
        Some(CoderMutationReasonCode::FsPathSensitive)
            | Some(CoderMutationReasonCode::FsEditInvalidRequest)
    ) {
        return Err(anyhow!(safety
            .reason_code
            .unwrap_or(CoderMutationReasonCode::FsPreviewFailed)
            .as_str()));
    }
    let target_path =
        resolve_authorized_path(&root, working_directory, Path::new(input.path.trim()), true)
            .map_err(|error| {
                if error.to_string().contains("workspace boundary violation") {
                    anyhow!(CoderMutationReasonCode::FsPathOutsideWorkspace.as_str())
                } else {
                    error
                }
            })?;
    safety.state = WorkspacePathSafetyState::InsideWorkspace;
    safety.reason_code = None;
    safety.canonical_path = Some(target_path.to_string_lossy().to_string());
    let (before_content, file_observation) = read_mutation_target(
        &root,
        working_directory,
        Path::new(input.path.trim()),
        input.create_if_missing,
        MAX_EDIT_FILE_BYTES,
    )?;
    let before_hash = sha256_hash(&before_content);
    if let Some(expected_hash) = input.expected_hash.as_deref() {
        if expected_hash != before_hash {
            return Err(anyhow!(CoderMutationReasonCode::FsEditStaleContent.as_str()));
        }
    }

    let after_content = apply_exact_text_edit(&before_content, &input)?;
    if after_content.len() > MAX_EDIT_FILE_BYTES {
        return Err(anyhow!("edit target exceeds byte limit"));
    }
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
        file_observation,
    })
}

pub fn apply_native_fs_edit(
    workspace_root: &Path,
    context: NativeFsEditApplyContext,
) -> Result<CoderMutationOutcome> {
    apply_native_fs_edit_in_directory(workspace_root, workspace_root, context)
}

pub(crate) fn apply_native_fs_edit_in_directory(
    authorization_root: &Path,
    working_directory: &Path,
    context: NativeFsEditApplyContext,
) -> Result<CoderMutationOutcome> {
    let input = context.input;
    let preview =
        preview_native_fs_edit_in_directory(authorization_root, working_directory, input.clone())?;
    let workspace = PinnedWorkspace::open(authorization_root).map_err(mutation_access_error)?;
    let parent = workspace
        .pin_parent(working_directory, Path::new(&input.path), true)
        .map_err(mutation_access_error)?;
    let mut opened = if let Some(expected) = preview.file_observation.as_ref() {
        let mut opened = parent.open_existing(true).map_err(mutation_access_error)?;
        let current = String::from_utf8(read_capped_bytes(
            opened.file_mut(),
            MAX_EDIT_FILE_BYTES as u64,
        )?)?;
        if opened.observation() != expected || sha256_hash(&current) != preview.before_hash {
            return Err(anyhow!(CoderMutationReasonCode::FsEditStaleContent.as_str()));
        }
        opened
    } else {
        parent.create_regular(true).map_err(mutation_access_error)?
    };
    opened
        .replace_content(preview.after_content.as_bytes())
        .map_err(mutation_access_error)?;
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
