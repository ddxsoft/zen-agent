use std::collections::BTreeMap;

use zen_agent_domain::{
    CoderBudgetDecision, CoderChangedFileSummary, CoderDiffPreview, CoderMutationOutcome,
    CoderMutationPreview, CoderMutationReasonCode, CoderMutationStatus, CoderRollbackHint,
    CoderRollbackHintKind, CoderToolKind, ReadonlyGitOutputState, ReadonlyGitOutputSummary,
    ReadonlyGitQueryKind, WorkspacePathSafetyDecision, WorkspacePathSafetyState,
};

#[test]
fn coder_tool_vocabulary_string_values_are_stable() {
    assert_eq!(CoderToolKind::FsEdit.as_str(), "native.fs.edit");
    assert_eq!(CoderToolKind::FsPatch.as_str(), "native.fs.patch");
    assert_eq!(CoderToolKind::GitStatus.as_str(), "native.git.status");
    assert_eq!(CoderToolKind::GitLog.as_str(), "native.git.log");
    assert_eq!(CoderToolKind::GitDiff.as_str(), "native.git.diff");
    assert_eq!(CoderToolKind::GitShow.as_str(), "native.git.show");

    assert_eq!(
        CoderMutationReasonCode::FsPreviewRequired.as_str(),
        "coder.fs.preview.required"
    );
    assert_eq!(
        CoderMutationReasonCode::FsPreviewFailed.as_str(),
        "coder.fs.preview.failed"
    );
    assert_eq!(
        CoderMutationReasonCode::FsEditInvalidRequest.as_str(),
        "coder.fs.edit.invalid_request"
    );
    assert_eq!(
        CoderMutationReasonCode::FsEditStaleContent.as_str(),
        "coder.fs.edit.stale_content"
    );
    assert_eq!(
        CoderMutationReasonCode::FsEditOldTextNotFound.as_str(),
        "coder.fs.edit.old_text_not_found"
    );
    assert_eq!(
        CoderMutationReasonCode::FsEditOldTextAmbiguous.as_str(),
        "coder.fs.edit.old_text_ambiguous"
    );
    assert_eq!(
        CoderMutationReasonCode::FsPatchInvalidDiff.as_str(),
        "coder.fs.patch.invalid_diff"
    );
    assert_eq!(
        CoderMutationReasonCode::FsPatchUnsupportedBinary.as_str(),
        "coder.fs.patch.unsupported_binary"
    );
    assert_eq!(
        CoderMutationReasonCode::FsPatchContextMismatch.as_str(),
        "coder.fs.patch.context_mismatch"
    );
    assert_eq!(
        CoderMutationReasonCode::FsPathOutsideWorkspace.as_str(),
        "coder.fs.path.outside_workspace"
    );
    assert_eq!(
        CoderMutationReasonCode::FsPathSensitive.as_str(),
        "coder.fs.path.sensitive"
    );
    assert_eq!(
        CoderMutationReasonCode::FsPathSymlinkEscape.as_str(),
        "coder.fs.path.symlink_escape"
    );
    assert_eq!(
        CoderMutationReasonCode::FsApplyApprovalRequired.as_str(),
        "coder.fs.apply.approval_required"
    );
    assert_eq!(
        CoderMutationReasonCode::FsApplyApprovalDenied.as_str(),
        "coder.fs.apply.approval_denied"
    );
    assert_eq!(
        CoderMutationReasonCode::FsApplySucceeded.as_str(),
        "coder.fs.apply.succeeded"
    );
    assert_eq!(
        CoderMutationReasonCode::FsApplyFailed.as_str(),
        "coder.fs.apply.failed"
    );
    assert_eq!(
        CoderMutationReasonCode::FsRollbackHintCreated.as_str(),
        "coder.fs.rollback.hint_created"
    );
    assert_eq!(
        CoderMutationReasonCode::GitRepoMissing.as_str(),
        "coder.git.repo_missing"
    );
    assert_eq!(
        CoderMutationReasonCode::GitRefInvalid.as_str(),
        "coder.git.ref_invalid"
    );
    assert_eq!(
        CoderMutationReasonCode::GitPathspecInvalid.as_str(),
        "coder.git.pathspec_invalid"
    );
    assert_eq!(
        CoderMutationReasonCode::GitReadonly.as_str(),
        "coder.git.readonly"
    );
    assert_eq!(
        CoderMutationReasonCode::GitOutputTruncated.as_str(),
        "coder.git.output.truncated"
    );
    assert_eq!(
        CoderMutationReasonCode::GitCommandFailed.as_str(),
        "coder.git.command_failed"
    );

    assert_eq!(
        WorkspacePathSafetyState::InsideWorkspace.as_str(),
        "inside_workspace"
    );
    assert_eq!(
        WorkspacePathSafetyState::OutsideWorkspace.as_str(),
        "outside_workspace"
    );
    assert_eq!(
        WorkspacePathSafetyState::SensitivePath.as_str(),
        "sensitive_path"
    );
    assert_eq!(
        WorkspacePathSafetyState::SymlinkEscape.as_str(),
        "symlink_escape"
    );
    assert_eq!(WorkspacePathSafetyState::NotChecked.as_str(), "not_checked");

    assert_eq!(CoderMutationStatus::PreviewReady.as_str(), "preview_ready");
    assert_eq!(
        CoderMutationStatus::ApprovalRequired.as_str(),
        "approval_required"
    );
    assert_eq!(CoderMutationStatus::Applied.as_str(), "applied");
    assert_eq!(CoderMutationStatus::Denied.as_str(), "denied");
    assert_eq!(CoderMutationStatus::Failed.as_str(), "failed");

    assert_eq!(
        CoderRollbackHintKind::RestorePreviousContent.as_str(),
        "restore_previous_content"
    );
    assert_eq!(
        CoderRollbackHintKind::RestorePreviousContents.as_str(),
        "restore_previous_contents"
    );
    assert_eq!(
        CoderRollbackHintKind::NoRollbackAvailable.as_str(),
        "no_rollback_available"
    );

    assert_eq!(ReadonlyGitQueryKind::Status.as_str(), "status");
    assert_eq!(ReadonlyGitQueryKind::Log.as_str(), "log");
    assert_eq!(ReadonlyGitQueryKind::Diff.as_str(), "diff");
    assert_eq!(ReadonlyGitQueryKind::Show.as_str(), "show");

    assert_eq!(ReadonlyGitOutputState::Ready.as_str(), "ready");
    assert_eq!(ReadonlyGitOutputState::RepoMissing.as_str(), "repo_missing");
    assert_eq!(ReadonlyGitOutputState::InvalidRef.as_str(), "invalid_ref");
    assert_eq!(
        ReadonlyGitOutputState::InvalidPathspec.as_str(),
        "invalid_pathspec"
    );
    assert_eq!(ReadonlyGitOutputState::Truncated.as_str(), "truncated");
    assert_eq!(ReadonlyGitOutputState::Failed.as_str(), "failed");
}

#[test]
fn coder_mutation_contracts_are_serializable() {
    let path_safety = WorkspacePathSafetyDecision {
        path: "src/lib.rs".to_owned(),
        canonical_path: Some("E:/workspace/src/lib.rs".to_owned()),
        state: WorkspacePathSafetyState::InsideWorkspace,
        reason_code: None,
    };
    let changed_file = CoderChangedFileSummary {
        path: "src/lib.rs".to_owned(),
        before_hash: Some("sha256:before".to_owned()),
        after_hash: Some("sha256:after".to_owned()),
        changed_lines: 2,
        changed_bytes: 42,
    };
    let diff = CoderDiffPreview {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        summary: "1 file changed".to_owned(),
        changed_files: vec![changed_file.clone()],
        truncated: false,
        original_bytes: 128,
        preview_bytes: 96,
    };
    let budget = CoderBudgetDecision {
        allowed: true,
        max_changed_files: 4,
        max_patch_bytes: 8192,
        reason_code: None,
    };
    let rollback_hint = CoderRollbackHint {
        kind: CoderRollbackHintKind::RestorePreviousContent,
        message: "restore src/lib.rs to before_hash".to_owned(),
        before_hashes: BTreeMap::from([("src/lib.rs".to_owned(), "sha256:before".to_owned())]),
    };
    let preview = CoderMutationPreview {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        workspace_root: "E:/workspace".to_owned(),
        status: CoderMutationStatus::ApprovalRequired,
        approval_required: true,
        path_safety: vec![path_safety],
        diff,
        budget,
        rollback_hint: Some(rollback_hint.clone()),
        reason_codes: vec![CoderMutationReasonCode::FsPreviewRequired],
    };
    let outcome = CoderMutationOutcome {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        status: CoderMutationStatus::Applied,
        changed_files: vec![changed_file],
        approval_id: Some("approval-1".to_owned()),
        rollback_hint: Some(rollback_hint),
        reason_code: Some(CoderMutationReasonCode::FsApplySucceeded),
        message: "applied".to_owned(),
    };
    let git_summary = ReadonlyGitOutputSummary {
        query_kind: ReadonlyGitQueryKind::Status,
        workspace_root: "E:/workspace".to_owned(),
        state: ReadonlyGitOutputState::Ready,
        repo_root: Some("E:/workspace".to_owned()),
        ref_name: None,
        pathspecs: vec!["src/lib.rs".to_owned()],
        truncated: false,
        original_bytes: 64,
        output_bytes: 64,
        reason_code: Some(CoderMutationReasonCode::GitReadonly),
    };

    let preview_json = serde_json::to_string(&preview).expect("preview serializes");
    let preview_roundtrip: CoderMutationPreview =
        serde_json::from_str(&preview_json).expect("preview deserializes");
    assert_eq!(preview_roundtrip, preview);

    let outcome_json = serde_json::to_string(&outcome).expect("outcome serializes");
    let outcome_roundtrip: CoderMutationOutcome =
        serde_json::from_str(&outcome_json).expect("outcome deserializes");
    assert_eq!(outcome_roundtrip, outcome);

    let git_json = serde_json::to_string(&git_summary).expect("git summary serializes");
    let git_roundtrip: ReadonlyGitOutputSummary =
        serde_json::from_str(&git_json).expect("git summary deserializes");
    assert_eq!(git_roundtrip, git_summary);
}

#[test]
fn native_fs_edit_contracts_are_serializable() {
    let changed_file_preview = CoderChangedFileSummary {
        path: "src/lib.rs".to_owned(),
        before_hash: Some("sha256:before".to_owned()),
        after_hash: None,
        changed_lines: 1,
        changed_bytes: 12,
    };
    let changed_file_applied = CoderChangedFileSummary {
        path: "src/lib.rs".to_owned(),
        before_hash: Some("sha256:before".to_owned()),
        after_hash: Some("sha256:after".to_owned()),
        changed_lines: 1,
        changed_bytes: 12,
    };
    let rollback_hint = CoderRollbackHint {
        kind: CoderRollbackHintKind::RestorePreviousContent,
        message: "restore src/lib.rs to sha256:before".to_owned(),
        before_hashes: BTreeMap::from([("src/lib.rs".to_owned(), "sha256:before".to_owned())]),
    };

    let preview = CoderMutationPreview {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        workspace_root: "E:/workspace".to_owned(),
        status: CoderMutationStatus::ApprovalRequired,
        approval_required: true,
        path_safety: vec![WorkspacePathSafetyDecision {
            path: "src/lib.rs".to_owned(),
            canonical_path: Some("E:/workspace/src/lib.rs".to_owned()),
            state: WorkspacePathSafetyState::InsideWorkspace,
            reason_code: None,
        }],
        diff: CoderDiffPreview {
            tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
            summary: "1 file changed".to_owned(),
            changed_files: vec![changed_file_preview],
            truncated: false,
            original_bytes: 64,
            preview_bytes: 48,
        },
        budget: CoderBudgetDecision {
            allowed: true,
            max_changed_files: 1,
            max_patch_bytes: 8192,
            reason_code: None,
        },
        rollback_hint: Some(rollback_hint.clone()),
        reason_codes: vec![
            CoderMutationReasonCode::FsPreviewRequired,
            CoderMutationReasonCode::FsRollbackHintCreated,
        ],
    };

    let applied = CoderMutationOutcome {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        status: CoderMutationStatus::Applied,
        changed_files: vec![changed_file_applied.clone()],
        approval_id: Some("approval-1".to_owned()),
        rollback_hint: Some(rollback_hint.clone()),
        reason_code: Some(CoderMutationReasonCode::FsApplySucceeded),
        message: "edit applied".to_owned(),
    };
    let denied = CoderMutationOutcome {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        status: CoderMutationStatus::Denied,
        changed_files: Vec::new(),
        approval_id: Some("approval-2".to_owned()),
        rollback_hint: Some(rollback_hint.clone()),
        reason_code: Some(CoderMutationReasonCode::FsApplyApprovalDenied),
        message: "approval denied".to_owned(),
    };
    let stale = CoderMutationOutcome {
        tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
        status: CoderMutationStatus::Failed,
        changed_files: vec![changed_file_applied],
        approval_id: Some("approval-3".to_owned()),
        rollback_hint: Some(rollback_hint),
        reason_code: Some(CoderMutationReasonCode::FsEditStaleContent),
        message: "file changed after preview".to_owned(),
    };

    for value in [
        serde_json::to_value(preview).expect("preview value"),
        serde_json::to_value(applied).expect("applied value"),
        serde_json::to_value(denied).expect("denied value"),
        serde_json::to_value(stale).expect("stale value"),
    ] {
        assert_eq!(
            serde_json::from_value::<serde_json::Value>(value.clone()).expect("json value"),
            value
        );
    }
}

#[test]
fn native_fs_patch_contracts_are_serializable() {
    let changed_file_a = CoderChangedFileSummary {
        path: "src/lib.rs".to_owned(),
        before_hash: Some("sha256:before-a".to_owned()),
        after_hash: Some("sha256:after-a".to_owned()),
        changed_lines: 3,
        changed_bytes: 44,
    };
    let changed_file_b = CoderChangedFileSummary {
        path: "src/main.rs".to_owned(),
        before_hash: Some("sha256:before-b".to_owned()),
        after_hash: Some("sha256:after-b".to_owned()),
        changed_lines: 1,
        changed_bytes: 12,
    };
    let rollback_hint = CoderRollbackHint {
        kind: CoderRollbackHintKind::RestorePreviousContents,
        message: "restore 2 files to previous hashes".to_owned(),
        before_hashes: BTreeMap::from([
            ("src/lib.rs".to_owned(), "sha256:before-a".to_owned()),
            ("src/main.rs".to_owned(), "sha256:before-b".to_owned()),
        ]),
    };
    let preview = CoderMutationPreview {
        tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
        workspace_root: "E:/workspace".to_owned(),
        status: CoderMutationStatus::ApprovalRequired,
        approval_required: true,
        path_safety: vec![
            WorkspacePathSafetyDecision {
                path: "src/lib.rs".to_owned(),
                canonical_path: Some("E:/workspace/src/lib.rs".to_owned()),
                state: WorkspacePathSafetyState::InsideWorkspace,
                reason_code: None,
            },
            WorkspacePathSafetyDecision {
                path: "src/main.rs".to_owned(),
                canonical_path: Some("E:/workspace/src/main.rs".to_owned()),
                state: WorkspacePathSafetyState::InsideWorkspace,
                reason_code: None,
            },
        ],
        diff: CoderDiffPreview {
            tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
            summary: "2 files changed, 4 lines changed".to_owned(),
            changed_files: vec![changed_file_a.clone(), changed_file_b.clone()],
            truncated: false,
            original_bytes: 256,
            preview_bytes: 180,
        },
        budget: CoderBudgetDecision {
            allowed: true,
            max_changed_files: 8,
            max_patch_bytes: 32768,
            reason_code: None,
        },
        rollback_hint: Some(rollback_hint.clone()),
        reason_codes: vec![
            CoderMutationReasonCode::FsPreviewRequired,
            CoderMutationReasonCode::FsRollbackHintCreated,
        ],
    };
    let applied = CoderMutationOutcome {
        tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
        status: CoderMutationStatus::Applied,
        changed_files: vec![changed_file_a.clone(), changed_file_b],
        approval_id: Some("approval-patch".to_owned()),
        rollback_hint: Some(rollback_hint.clone()),
        reason_code: Some(CoderMutationReasonCode::FsApplySucceeded),
        message: "patch applied".to_owned(),
    };
    let invalid_diff = CoderMutationOutcome {
        tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
        status: CoderMutationStatus::Failed,
        changed_files: Vec::new(),
        approval_id: None,
        rollback_hint: None,
        reason_code: Some(CoderMutationReasonCode::FsPatchInvalidDiff),
        message: "invalid unified diff".to_owned(),
    };
    let context_mismatch = CoderMutationOutcome {
        tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
        status: CoderMutationStatus::Failed,
        changed_files: vec![changed_file_a],
        approval_id: Some("approval-stale".to_owned()),
        rollback_hint: Some(rollback_hint),
        reason_code: Some(CoderMutationReasonCode::FsPatchContextMismatch),
        message: "patch context mismatch".to_owned(),
    };

    for value in [
        serde_json::to_value(preview).expect("preview value"),
        serde_json::to_value(applied).expect("applied value"),
        serde_json::to_value(invalid_diff).expect("invalid diff value"),
        serde_json::to_value(context_mismatch).expect("context mismatch value"),
    ] {
        assert_eq!(
            serde_json::from_value::<serde_json::Value>(value.clone()).expect("json value"),
            value
        );
    }
}

#[test]
fn readonly_git_contracts_are_serializable() {
    let cases = [
        (
            ReadonlyGitQueryKind::Status,
            ReadonlyGitOutputState::Ready,
            Some(CoderMutationReasonCode::GitReadonly),
        ),
        (
            ReadonlyGitQueryKind::Log,
            ReadonlyGitOutputState::RepoMissing,
            Some(CoderMutationReasonCode::GitRepoMissing),
        ),
        (
            ReadonlyGitQueryKind::Diff,
            ReadonlyGitOutputState::InvalidPathspec,
            Some(CoderMutationReasonCode::GitPathspecInvalid),
        ),
        (
            ReadonlyGitQueryKind::Show,
            ReadonlyGitOutputState::InvalidRef,
            Some(CoderMutationReasonCode::GitRefInvalid),
        ),
        (
            ReadonlyGitQueryKind::Diff,
            ReadonlyGitOutputState::Truncated,
            Some(CoderMutationReasonCode::GitOutputTruncated),
        ),
        (
            ReadonlyGitQueryKind::Show,
            ReadonlyGitOutputState::Failed,
            Some(CoderMutationReasonCode::GitCommandFailed),
        ),
    ];

    for (query_kind, state, reason_code) in cases {
        let summary = ReadonlyGitOutputSummary {
            query_kind,
            workspace_root: "E:/workspace".to_owned(),
            state,
            repo_root: Some("E:/workspace".to_owned()),
            ref_name: Some("HEAD".to_owned()),
            pathspecs: vec!["src/lib.rs".to_owned()],
            truncated: state == ReadonlyGitOutputState::Truncated,
            original_bytes: 4096,
            output_bytes: 1024,
            reason_code,
        };
        let json = serde_json::to_string(&summary).expect("git summary serializes");
        let roundtrip: ReadonlyGitOutputSummary =
            serde_json::from_str(&json).expect("git summary deserializes");
        assert_eq!(roundtrip, summary);
    }
}
