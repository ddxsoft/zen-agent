use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoderToolKind {
    FsEdit,
    FsPatch,
    GitStatus,
    GitLog,
    GitDiff,
    GitShow,
}

impl CoderToolKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FsEdit => "native.fs.edit",
            Self::FsPatch => "native.fs.patch",
            Self::GitStatus => "native.git.status",
            Self::GitLog => "native.git.log",
            Self::GitDiff => "native.git.diff",
            Self::GitShow => "native.git.show",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoderMutationReasonCode {
    FsPreviewRequired,
    FsPreviewFailed,
    FsEditInvalidRequest,
    FsEditStaleContent,
    FsEditOldTextNotFound,
    FsEditOldTextAmbiguous,
    FsPatchInvalidDiff,
    FsPatchUnsupportedBinary,
    FsPatchContextMismatch,
    FsPathOutsideWorkspace,
    FsPathSensitive,
    FsPathSymlinkEscape,
    FsApplyApprovalRequired,
    FsApplyApprovalDenied,
    FsApplySucceeded,
    FsApplyFailed,
    FsRollbackHintCreated,
    GitRepoMissing,
    GitRefInvalid,
    GitPathspecInvalid,
    GitReadonly,
    GitOutputTruncated,
    GitCommandFailed,
    GitUnsupported,
    GitBudgetExceeded,
    GitResourceChanged,
    GitUnbornHead,
}

impl CoderMutationReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FsPreviewRequired => "coder.fs.preview.required",
            Self::FsPreviewFailed => "coder.fs.preview.failed",
            Self::FsEditInvalidRequest => "coder.fs.edit.invalid_request",
            Self::FsEditStaleContent => "coder.fs.edit.stale_content",
            Self::FsEditOldTextNotFound => "coder.fs.edit.old_text_not_found",
            Self::FsEditOldTextAmbiguous => "coder.fs.edit.old_text_ambiguous",
            Self::FsPatchInvalidDiff => "coder.fs.patch.invalid_diff",
            Self::FsPatchUnsupportedBinary => "coder.fs.patch.unsupported_binary",
            Self::FsPatchContextMismatch => "coder.fs.patch.context_mismatch",
            Self::FsPathOutsideWorkspace => "coder.fs.path.outside_workspace",
            Self::FsPathSensitive => "coder.fs.path.sensitive",
            Self::FsPathSymlinkEscape => "coder.fs.path.symlink_escape",
            Self::FsApplyApprovalRequired => "coder.fs.apply.approval_required",
            Self::FsApplyApprovalDenied => "coder.fs.apply.approval_denied",
            Self::FsApplySucceeded => "coder.fs.apply.succeeded",
            Self::FsApplyFailed => "coder.fs.apply.failed",
            Self::FsRollbackHintCreated => "coder.fs.rollback.hint_created",
            Self::GitRepoMissing => "coder.git.repo_missing",
            Self::GitRefInvalid => "coder.git.ref_invalid",
            Self::GitPathspecInvalid => "coder.git.pathspec_invalid",
            Self::GitReadonly => "coder.git.readonly",
            Self::GitOutputTruncated => "coder.git.output.truncated",
            Self::GitCommandFailed => "coder.git.command_failed",
            Self::GitUnsupported => "coder.git.unsupported",
            Self::GitBudgetExceeded => "coder.git.budget_exceeded",
            Self::GitResourceChanged => "coder.git.resource_changed",
            Self::GitUnbornHead => "coder.git.unborn_head",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspacePathSafetyState {
    InsideWorkspace,
    OutsideWorkspace,
    SensitivePath,
    SymlinkEscape,
    NotChecked,
}

impl WorkspacePathSafetyState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InsideWorkspace => "inside_workspace",
            Self::OutsideWorkspace => "outside_workspace",
            Self::SensitivePath => "sensitive_path",
            Self::SymlinkEscape => "symlink_escape",
            Self::NotChecked => "not_checked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoderMutationStatus {
    PreviewReady,
    ApprovalRequired,
    Applied,
    Denied,
    Failed,
}

impl CoderMutationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreviewReady => "preview_ready",
            Self::ApprovalRequired => "approval_required",
            Self::Applied => "applied",
            Self::Denied => "denied",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoderRollbackHintKind {
    RestorePreviousContent,
    RestorePreviousContents,
    NoRollbackAvailable,
}

impl CoderRollbackHintKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RestorePreviousContent => "restore_previous_content",
            Self::RestorePreviousContents => "restore_previous_contents",
            Self::NoRollbackAvailable => "no_rollback_available",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadonlyGitQueryKind {
    Status,
    Log,
    Diff,
    Show,
}

impl ReadonlyGitQueryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Log => "log",
            Self::Diff => "diff",
            Self::Show => "show",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadonlyGitOutputState {
    Ready,
    RepoMissing,
    InvalidRef,
    InvalidPathspec,
    Truncated,
    Failed,
    Unsupported,
    BudgetExceeded,
    ResourceChanged,
}

impl ReadonlyGitOutputState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::RepoMissing => "repo_missing",
            Self::InvalidRef => "invalid_ref",
            Self::InvalidPathspec => "invalid_pathspec",
            Self::Truncated => "truncated",
            Self::Failed => "failed",
            Self::Unsupported => "unsupported",
            Self::BudgetExceeded => "budget_exceeded",
            Self::ResourceChanged => "resource_changed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePathSafetyDecision {
    pub path: String,
    pub canonical_path: Option<String>,
    pub state: WorkspacePathSafetyState,
    pub reason_code: Option<CoderMutationReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoderChangedFileSummary {
    pub path: String,
    pub before_hash: Option<String>,
    pub after_hash: Option<String>,
    pub changed_lines: u32,
    pub changed_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoderDiffPreview {
    pub tool_name: String,
    pub summary: String,
    pub changed_files: Vec<CoderChangedFileSummary>,
    pub truncated: bool,
    pub original_bytes: u64,
    pub preview_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoderBudgetDecision {
    pub allowed: bool,
    pub max_changed_files: u32,
    pub max_patch_bytes: u64,
    pub reason_code: Option<CoderMutationReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoderRollbackHint {
    pub kind: CoderRollbackHintKind,
    pub message: String,
    pub before_hashes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoderMutationPreview {
    pub tool_name: String,
    pub workspace_root: String,
    pub status: CoderMutationStatus,
    pub approval_required: bool,
    pub path_safety: Vec<WorkspacePathSafetyDecision>,
    pub diff: CoderDiffPreview,
    pub budget: CoderBudgetDecision,
    pub rollback_hint: Option<CoderRollbackHint>,
    pub reason_codes: Vec<CoderMutationReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoderMutationOutcome {
    pub tool_name: String,
    pub status: CoderMutationStatus,
    pub changed_files: Vec<CoderChangedFileSummary>,
    pub approval_id: Option<String>,
    pub rollback_hint: Option<CoderRollbackHint>,
    pub reason_code: Option<CoderMutationReasonCode>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadonlyGitOutputSummary {
    pub query_kind: ReadonlyGitQueryKind,
    pub workspace_root: String,
    pub state: ReadonlyGitOutputState,
    pub repo_root: Option<String>,
    pub ref_name: Option<String>,
    pub pathspecs: Vec<String>,
    pub truncated: bool,
    pub original_bytes: u64,
    pub output_bytes: u64,
    pub reason_code: Option<CoderMutationReasonCode>,
}
