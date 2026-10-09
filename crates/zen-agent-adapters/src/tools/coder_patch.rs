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

const MAX_PATCH_BYTES: usize = 64 * 1024;
const MAX_PATCH_FILE_BYTES: usize = 256 * 1024;
const MAX_PATCH_FILES: usize = 16;
const MAX_PATCH_HUNKS: usize = 128;
const MAX_CHANGED_LINES: u32 = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeFsPatchInput {
    pub patch: String,
    #[serde(default)]
    pub expected_files: Vec<String>,
    #[serde(default = "strict_apply_mode")]
    pub apply_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedNativeFsPatch {
    pub files: Vec<ParsedPatchFile>,
    pub diff: CoderDiffPreview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFsPatchPreviewRecord {
    pub input: NativeFsPatchInput,
    pub preview: CoderMutationPreview,
    pub files: Vec<NativeFsPatchPreviewFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFsPatchPreviewFile {
    pub path: String,
    pub target_path: PathBuf,
    pub before_content: String,
    pub after_content: String,
    pub before_hash: String,
    pub(crate) file_observation: Option<FileObservation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFsPatchApplyContext {
    pub input: NativeFsPatchInput,
    pub approval_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPatchFile {
    pub path: String,
    pub hunks: Vec<ParsedPatchHunk>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPatchHunk {
    pub header: String,
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub lines: Vec<ParsedPatchLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPatchLine {
    pub kind: ParsedPatchLineKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedPatchLineKind {
    Context,
    Remove,
    Add,
}

pub fn parse_native_fs_patch(
    workspace_root: &Path,
    input: NativeFsPatchInput,
) -> Result<ParsedNativeFsPatch> {
    if input.apply_mode.trim().is_empty() || input.apply_mode == "strict" {
        parse_strict_patch(workspace_root, input)
    } else {
        Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))
    }
}

pub fn preview_native_fs_patch(
    workspace_root: &Path,
    input: NativeFsPatchInput,
) -> Result<NativeFsPatchPreviewRecord> {
    preview_native_fs_patch_in_directory(workspace_root, workspace_root, input)
}

pub(crate) fn preview_native_fs_patch_in_directory(
    authorization_root: &Path,
    working_directory: &Path,
    input: NativeFsPatchInput,
) -> Result<NativeFsPatchPreviewRecord> {
    let root = canonical_workspace_root(authorization_root)?;
    let parsed = parse_native_fs_patch(working_directory, input.clone())?;
    let mut path_safety = Vec::new();
    let mut preview_files = Vec::new();
    let mut changed_files = Vec::new();
    let mut before_hashes = BTreeMap::new();

    for parsed_file in &parsed.files {
        let safety = classify_workspace_mutation_path(&root, &parsed_file.path);
        if safety.state != WorkspacePathSafetyState::InsideWorkspace {
            return Err(anyhow!(safety
                .reason_code
                .unwrap_or(CoderMutationReasonCode::FsPatchInvalidDiff)
                .as_str()));
        }
        let target_path = resolve_authorized_path(
            &root,
            working_directory,
            Path::new(&parsed_file.path),
            false,
        )?;
        let (before_content, file_observation) = read_mutation_target(
            &root,
            working_directory,
            Path::new(&parsed_file.path),
            false,
            MAX_PATCH_FILE_BYTES,
        )
        .map_err(|error| {
            if error.to_string().contains("byte limit") {
                anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str())
            } else {
                error
            }
        })?;
        let before_hash = sha256_hash(&before_content);
        let after_content = apply_patch_to_content(&before_content, parsed_file)?;
        if after_content.len() > MAX_PATCH_FILE_BYTES {
            return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
        }
        let changed = CoderChangedFileSummary {
            before_hash: Some(before_hash.clone()),
            ..changed_file_summary(parsed_file)?
        };
        before_hashes.insert(parsed_file.path.clone(), before_hash.clone());
        path_safety.push(WorkspacePathSafetyDecision {
            canonical_path: Some(target_path.to_string_lossy().to_string()),
            ..safety
        });
        changed_files.push(changed);
        preview_files.push(NativeFsPatchPreviewFile {
            path: parsed_file.path.clone(),
            target_path,
            before_content,
            after_content,
            before_hash,
            file_observation,
        });
    }

    let changed_line_total = changed_files
        .iter()
        .map(|file| file.changed_lines)
        .sum::<u32>();
    let diff = CoderDiffPreview {
        changed_files,
        ..parsed.diff
    };
    let rollback_hint = CoderRollbackHint {
        kind: CoderRollbackHintKind::RestorePreviousContents,
        message: format!("restore {} files to previous hashes", before_hashes.len()),
        before_hashes,
    };
    let preview = CoderMutationPreview {
        tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
        workspace_root: root.to_string_lossy().to_string(),
        status: CoderMutationStatus::ApprovalRequired,
        approval_required: true,
        path_safety,
        diff,
        budget: CoderBudgetDecision {
            allowed: true,
            max_changed_files: MAX_PATCH_FILES as u32,
            max_patch_bytes: MAX_PATCH_BYTES as u64,
            reason_code: None,
        },
        rollback_hint: Some(rollback_hint),
        reason_codes: vec![
            CoderMutationReasonCode::FsPreviewRequired,
            CoderMutationReasonCode::FsRollbackHintCreated,
        ],
    };

    if changed_line_total > MAX_CHANGED_LINES {
        return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
    }

    Ok(NativeFsPatchPreviewRecord {
        input,
        preview,
        files: preview_files,
    })
}

pub fn apply_native_fs_patch(
    workspace_root: &Path,
    context: NativeFsPatchApplyContext,
) -> Result<CoderMutationOutcome> {
    apply_native_fs_patch_in_directory(workspace_root, workspace_root, context)
}

pub(crate) fn apply_native_fs_patch_in_directory(
    authorization_root: &Path,
    working_directory: &Path,
    context: NativeFsPatchApplyContext,
) -> Result<CoderMutationOutcome> {
    let preview =
        preview_native_fs_patch_in_directory(authorization_root, working_directory, context.input)?;
    let workspace = PinnedWorkspace::open(authorization_root).map_err(mutation_access_error)?;
    let mut opened_files = Vec::new();
    let mut changed_files = Vec::new();
    for file in &preview.files {
        let mut opened = workspace
            .pin_parent(working_directory, Path::new(&file.path), false)
            .map_err(mutation_access_error)?
            .open_existing(true)
            .map_err(mutation_access_error)?;
        let current = String::from_utf8(read_capped_bytes(
            opened.file_mut(),
            MAX_PATCH_FILE_BYTES as u64,
        )?)?;
        if file.file_observation.as_ref() != Some(opened.observation())
            || sha256_hash(&current) != file.before_hash
        {
            return Err(anyhow!(
                CoderMutationReasonCode::FsPatchContextMismatch.as_str()
            ));
        }
        opened.verify_unchanged().map_err(mutation_access_error)?;
        opened_files.push(opened);
    }
    for (file, opened) in preview.files.iter().zip(opened_files.iter_mut()) {
        opened
            .replace_content(file.after_content.as_bytes())
            .map_err(mutation_access_error)?;
        let after_hash = sha256_hash(&file.after_content);
        let changed = preview
            .preview
            .diff
            .changed_files
            .iter()
            .find(|changed| changed.path == file.path)
            .cloned()
            .ok_or_else(|| anyhow!("patch changed file summary missing"))?;
        changed_files.push(CoderChangedFileSummary {
            after_hash: Some(after_hash),
            ..changed
        });
    }

    Ok(CoderMutationOutcome {
        tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
        status: CoderMutationStatus::Applied,
        changed_files,
        approval_id: context.approval_id,
        rollback_hint: preview.preview.rollback_hint,
        reason_code: Some(CoderMutationReasonCode::FsApplySucceeded),
        message: "structured patch applied".to_owned(),
    })
}

pub fn failed_patch_outcome(
    reason_code: CoderMutationReasonCode,
    message: String,
) -> CoderMutationOutcome {
    CoderMutationOutcome {
        tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
        status: CoderMutationStatus::Failed,
        changed_files: Vec::new(),
        approval_id: None,
        rollback_hint: None,
        reason_code: Some(reason_code),
        message,
    }
}

fn parse_strict_patch(
    workspace_root: &Path,
    input: NativeFsPatchInput,
) -> Result<ParsedNativeFsPatch> {
    if input.patch.trim().is_empty() || input.patch.len() > MAX_PATCH_BYTES {
        return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
    }
    if input.patch.contains("Binary files ") || input.patch.contains("GIT binary patch") {
        return Err(anyhow!(
            CoderMutationReasonCode::FsPatchUnsupportedBinary.as_str()
        ));
    }
    if input.patch.contains("rename from ")
        || input.patch.contains("rename to ")
        || input.patch.contains("deleted file mode ")
        || input.patch.contains("new file mode ")
    {
        return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
    }

    let root = canonical_workspace_root(workspace_root)?;
    let lines = input.patch.lines().collect::<Vec<_>>();
    let mut index = 0usize;
    let mut files = Vec::new();
    let mut total_hunks = 0usize;

    while index < lines.len() {
        let line = lines[index];
        if line.starts_with("diff --git ") {
            index += 1;
            continue;
        }
        if !line.starts_with("--- ") {
            return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
        }

        let old_path = parse_file_header(line, "--- ")?;
        index += 1;
        let new_header = lines
            .get(index)
            .ok_or_else(|| anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))?;
        let new_path = parse_file_header(new_header, "+++ ")?;
        index += 1;

        if old_path == "/dev/null" || new_path == "/dev/null" {
            return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
        }
        let path = strip_diff_prefix(&new_path);
        if strip_diff_prefix(&old_path) != path {
            return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
        }
        validate_expected_file(&path, &input.expected_files)?;
        let safety = classify_workspace_mutation_path(&root, &path);
        if safety.state != WorkspacePathSafetyState::InsideWorkspace {
            return Err(anyhow!(safety
                .reason_code
                .unwrap_or(CoderMutationReasonCode::FsPatchInvalidDiff)
                .as_str()));
        }

        let mut hunks = Vec::new();
        while index < lines.len() {
            let hunk_header = lines[index];
            if hunk_header.starts_with("--- ") || hunk_header.starts_with("diff --git ") {
                break;
            }
            if !hunk_header.starts_with("@@ ") {
                return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
            }
            let (old_start, old_count, new_start, new_count) = parse_hunk_header(hunk_header)?;
            index += 1;
            let mut hunk_lines = Vec::new();
            while index < lines.len() {
                let patch_line = lines[index];
                if patch_line.starts_with("@@ ")
                    || patch_line.starts_with("--- ")
                    || patch_line.starts_with("diff --git ")
                {
                    break;
                }
                if patch_line == r"\ No newline at end of file" {
                    index += 1;
                    continue;
                }
                let (kind, text) = parse_patch_line(patch_line)?;
                hunk_lines.push(ParsedPatchLine { kind, text });
                index += 1;
            }
            total_hunks += 1;
            if total_hunks > MAX_PATCH_HUNKS {
                return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
            }
            hunks.push(ParsedPatchHunk {
                header: hunk_header.to_owned(),
                old_start,
                old_count,
                new_start,
                new_count,
                lines: hunk_lines,
            });
        }

        if hunks.is_empty() {
            return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
        }
        files.push(ParsedPatchFile { path, hunks });
        if files.len() > MAX_PATCH_FILES {
            return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
        }
    }

    if files.is_empty() {
        return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
    }

    let changed_files = files
        .iter()
        .map(changed_file_summary)
        .collect::<Result<Vec<_>>>()?;
    let changed_line_total = changed_files
        .iter()
        .map(|file| file.changed_lines)
        .sum::<u32>();
    if changed_line_total > MAX_CHANGED_LINES {
        return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
    }

    let diff = CoderDiffPreview {
        tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
        summary: format!(
            "{} files changed, {} lines changed",
            changed_files.len(),
            changed_line_total
        ),
        changed_files,
        truncated: false,
        original_bytes: input.patch.len() as u64,
        preview_bytes: input.patch.len() as u64,
    };

    Ok(ParsedNativeFsPatch { files, diff })
}

fn strict_apply_mode() -> String {
    "strict".to_owned()
}

fn parse_file_header(line: &str, prefix: &str) -> Result<String> {
    line.strip_prefix(prefix)
        .and_then(|value| value.split_whitespace().next())
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))
}

fn strip_diff_prefix(path: &str) -> String {
    path.strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .unwrap_or(path)
        .replace('\\', "/")
}

fn validate_expected_file(path: &str, expected_files: &[String]) -> Result<()> {
    if expected_files.is_empty() {
        return Ok(());
    }
    if expected_files
        .iter()
        .any(|expected| expected.replace('\\', "/") == path)
    {
        Ok(())
    } else {
        Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))
    }
}

fn parse_hunk_header(header: &str) -> Result<(u32, u32, u32, u32)> {
    let body = header
        .strip_prefix("@@ ")
        .and_then(|value| value.split(" @@").next())
        .ok_or_else(|| anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))?;
    let mut parts = body.split_whitespace();
    let old_range = parts
        .next()
        .and_then(|value| value.strip_prefix('-'))
        .ok_or_else(|| anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))?;
    let new_range = parts
        .next()
        .and_then(|value| value.strip_prefix('+'))
        .ok_or_else(|| anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))?;
    let (old_start, old_count) = parse_range(old_range)?;
    let (new_start, new_count) = parse_range(new_range)?;
    Ok((old_start, old_count, new_start, new_count))
}

fn parse_range(value: &str) -> Result<(u32, u32)> {
    let mut parts = value.split(',');
    let start = parts
        .next()
        .and_then(|item| item.parse::<u32>().ok())
        .ok_or_else(|| anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))?;
    let count = parts
        .next()
        .map(|item| item.parse::<u32>())
        .transpose()
        .map_err(|_| anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))?
        .unwrap_or(1);
    Ok((start, count))
}

fn parse_patch_line(line: &str) -> Result<(ParsedPatchLineKind, String)> {
    let (kind, text) = match line.as_bytes().first().copied() {
        Some(b' ') => (ParsedPatchLineKind::Context, &line[1..]),
        Some(b'-') => (ParsedPatchLineKind::Remove, &line[1..]),
        Some(b'+') => (ParsedPatchLineKind::Add, &line[1..]),
        _ => return Err(anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str())),
    };
    Ok((kind, text.to_owned()))
}

fn changed_file_summary(file: &ParsedPatchFile) -> Result<CoderChangedFileSummary> {
    let changed_lines = file
        .hunks
        .iter()
        .flat_map(|hunk| hunk.lines.iter())
        .filter(|line| {
            matches!(
                line.kind,
                ParsedPatchLineKind::Remove | ParsedPatchLineKind::Add
            )
        })
        .count()
        .try_into()
        .map_err(|_| anyhow!(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()))?;
    let changed_bytes = file
        .hunks
        .iter()
        .flat_map(|hunk| hunk.lines.iter())
        .filter(|line| {
            matches!(
                line.kind,
                ParsedPatchLineKind::Remove | ParsedPatchLineKind::Add
            )
        })
        .map(|line| line.text.len() as u64)
        .sum::<u64>()
        .max(1);
    Ok(CoderChangedFileSummary {
        path: file.path.clone(),
        before_hash: None,
        after_hash: None,
        changed_lines,
        changed_bytes,
    })
}

fn apply_patch_to_content(before_content: &str, file: &ParsedPatchFile) -> Result<String> {
    let before_lines = split_lines_preserving_newline(before_content);
    let mut output = Vec::new();
    let mut cursor = 0usize;

    for hunk in &file.hunks {
        let hunk_start = hunk.old_start.saturating_sub(1) as usize;
        if hunk_start < cursor || hunk_start > before_lines.len() {
            return Err(anyhow!(
                CoderMutationReasonCode::FsPatchContextMismatch.as_str()
            ));
        }
        output.extend(before_lines[cursor..hunk_start].iter().cloned());
        let mut source_index = hunk_start;

        for line in &hunk.lines {
            match line.kind {
                ParsedPatchLineKind::Context => {
                    let expected = line_with_newline(&line.text);
                    if before_lines.get(source_index).map(String::as_str) != Some(expected.as_str())
                    {
                        return Err(anyhow!(
                            CoderMutationReasonCode::FsPatchContextMismatch.as_str()
                        ));
                    }
                    output.push(expected);
                    source_index += 1;
                }
                ParsedPatchLineKind::Remove => {
                    let expected = line_with_newline(&line.text);
                    if before_lines.get(source_index).map(String::as_str) != Some(expected.as_str())
                    {
                        return Err(anyhow!(
                            CoderMutationReasonCode::FsPatchContextMismatch.as_str()
                        ));
                    }
                    source_index += 1;
                }
                ParsedPatchLineKind::Add => {
                    output.push(line_with_newline(&line.text));
                }
            }
        }
        cursor = source_index;
    }

    output.extend(before_lines[cursor..].iter().cloned());
    Ok(output.concat())
}

fn split_lines_preserving_newline(content: &str) -> Vec<String> {
    content
        .split_inclusive('\n')
        .map(ToOwned::to_owned)
        .collect()
}

fn line_with_newline(text: &str) -> String {
    format!("{text}\n")
}

fn sha256_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}
