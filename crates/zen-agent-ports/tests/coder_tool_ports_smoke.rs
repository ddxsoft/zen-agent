use std::collections::BTreeMap;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    CoderBudgetDecision, CoderChangedFileSummary, CoderDiffPreview, CoderMutationOutcome,
    CoderMutationPreview, CoderMutationReasonCode, CoderMutationStatus, CoderRollbackHint,
    CoderRollbackHintKind, CoderToolKind, ReadonlyGitOutputState, ReadonlyGitOutputSummary,
    ReadonlyGitQueryKind, WorkspacePathSafetyDecision, WorkspacePathSafetyState,
};
use zen_agent_ports::{
    ApplyApprovedMutationRequest, CoderMutationPort, ParsePatchRequest, PatchParserPort,
    PreviewEditRequest, PreviewPatchRequest, ReadonlyGitPort, ReadonlyGitRequest,
};

#[derive(Debug, Default)]
struct FakeCoderTools;

fn preview_for(tool_name: &str, workspace_root: String) -> CoderMutationPreview {
    let changed_file = CoderChangedFileSummary {
        path: "src/lib.rs".to_owned(),
        before_hash: Some("sha256:before".to_owned()),
        after_hash: None,
        changed_lines: 2,
        changed_bytes: 42,
    };

    CoderMutationPreview {
        tool_name: tool_name.to_owned(),
        workspace_root,
        status: CoderMutationStatus::ApprovalRequired,
        approval_required: true,
        path_safety: vec![WorkspacePathSafetyDecision {
            path: "src/lib.rs".to_owned(),
            canonical_path: Some("E:/workspace/src/lib.rs".to_owned()),
            state: WorkspacePathSafetyState::InsideWorkspace,
            reason_code: None,
        }],
        diff: CoderDiffPreview {
            tool_name: tool_name.to_owned(),
            summary: "1 file changed".to_owned(),
            changed_files: vec![changed_file],
            truncated: false,
            original_bytes: 128,
            preview_bytes: 96,
        },
        budget: CoderBudgetDecision {
            allowed: true,
            max_changed_files: 4,
            max_patch_bytes: 8192,
            reason_code: None,
        },
        rollback_hint: Some(CoderRollbackHint {
            kind: CoderRollbackHintKind::RestorePreviousContent,
            message: "restore src/lib.rs".to_owned(),
            before_hashes: BTreeMap::from([("src/lib.rs".to_owned(), "sha256:before".to_owned())]),
        }),
        reason_codes: vec![CoderMutationReasonCode::FsPreviewRequired],
    }
}

#[async_trait]
impl CoderMutationPort for FakeCoderTools {
    async fn preview_edit(&self, request: PreviewEditRequest) -> Result<CoderMutationPreview> {
        Ok(preview_for(
            CoderToolKind::FsEdit.as_str(),
            request.workspace_root,
        ))
    }

    async fn preview_patch(&self, request: PreviewPatchRequest) -> Result<CoderMutationPreview> {
        Ok(preview_for(
            CoderToolKind::FsPatch.as_str(),
            request.workspace_root,
        ))
    }

    async fn apply_approved_mutation(
        &self,
        request: ApplyApprovedMutationRequest,
    ) -> Result<CoderMutationOutcome> {
        Ok(CoderMutationOutcome {
            tool_name: CoderToolKind::FsEdit.as_str().to_owned(),
            status: CoderMutationStatus::Applied,
            changed_files: vec![CoderChangedFileSummary {
                path: "src/lib.rs".to_owned(),
                before_hash: Some("sha256:before".to_owned()),
                after_hash: Some("sha256:after".to_owned()),
                changed_lines: 2,
                changed_bytes: 42,
            }],
            approval_id: Some(request.approval_id),
            rollback_hint: None,
            reason_code: Some(CoderMutationReasonCode::FsApplySucceeded),
            message: "applied from approved preview".to_owned(),
        })
    }
}

#[async_trait]
impl PatchParserPort for FakeCoderTools {
    async fn parse_patch(&self, _request: ParsePatchRequest) -> Result<CoderDiffPreview> {
        Ok(CoderDiffPreview {
            tool_name: CoderToolKind::FsPatch.as_str().to_owned(),
            summary: "parsed patch".to_owned(),
            changed_files: vec![CoderChangedFileSummary {
                path: "src/lib.rs".to_owned(),
                before_hash: None,
                after_hash: None,
                changed_lines: 2,
                changed_bytes: 42,
            }],
            truncated: false,
            original_bytes: 128,
            preview_bytes: 96,
        })
    }
}

#[async_trait]
impl ReadonlyGitPort for FakeCoderTools {
    async fn query(&self, request: ReadonlyGitRequest) -> Result<ReadonlyGitOutputSummary> {
        Ok(ReadonlyGitOutputSummary {
            query_kind: request.query_kind,
            workspace_root: request.workspace_root,
            state: ReadonlyGitOutputState::Ready,
            repo_root: Some("E:/workspace".to_owned()),
            ref_name: request.ref_name,
            pathspecs: request.pathspecs,
            truncated: false,
            original_bytes: 64,
            output_bytes: 64,
            reason_code: Some(CoderMutationReasonCode::GitReadonly),
        })
    }
}

#[tokio::test]
async fn coder_tool_ports_are_object_safe_and_async_callable() -> Result<()> {
    let tools = FakeCoderTools;

    let edit_preview = tools
        .preview_edit(PreviewEditRequest {
            workspace_root: "E:/workspace".to_owned(),
            path: "src/lib.rs".to_owned(),
            expected_hash: Some("sha256:before".to_owned()),
            old_text: "old".to_owned(),
            new_text: "new".to_owned(),
            create_if_missing: false,
        })
        .await?;
    assert_eq!(edit_preview.tool_name, "native.fs.edit");

    let patch_preview = tools
        .preview_patch(PreviewPatchRequest {
            workspace_root: "E:/workspace".to_owned(),
            patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n".to_owned(),
            expected_files: vec!["src/lib.rs".to_owned()],
            apply_mode: "strict".to_owned(),
        })
        .await?;
    assert_eq!(patch_preview.tool_name, "native.fs.patch");

    let outcome = tools
        .apply_approved_mutation(ApplyApprovedMutationRequest {
            preview_id: "preview-1".to_owned(),
            approval_id: "approval-1".to_owned(),
            workspace_root: "E:/workspace".to_owned(),
        })
        .await?;
    assert_eq!(outcome.status, CoderMutationStatus::Applied);

    let parsed = tools
        .parse_patch(ParsePatchRequest {
            workspace_root: "E:/workspace".to_owned(),
            patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n".to_owned(),
        })
        .await?;
    assert_eq!(parsed.tool_name, "native.fs.patch");

    for query_kind in [
        ReadonlyGitQueryKind::Status,
        ReadonlyGitQueryKind::Log,
        ReadonlyGitQueryKind::Diff,
        ReadonlyGitQueryKind::Show,
    ] {
        let summary = tools
            .query(ReadonlyGitRequest {
                workspace_root: "E:/workspace".to_owned(),
                working_directory: "E:/workspace".to_owned(),
                include_branch: true,
                max_count: 20,
                scope: zen_agent_domain::ReadonlyGitDiffScope::WorkingTree,
                query_kind,
                ref_name: Some("HEAD".to_owned()),
                pathspecs: vec!["src/lib.rs".to_owned()],
                max_output_bytes: 4096,
            })
            .await?;
        assert_eq!(summary.state, ReadonlyGitOutputState::Ready);
    }

    Ok(())
}

#[test]
fn patch_and_readonly_git_requests_preserve_m3_inputs() {
    let preview_patch = PreviewPatchRequest {
        workspace_root: "E:/workspace".to_owned(),
        patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n".to_owned(),
        expected_files: vec!["src/lib.rs".to_owned()],
        apply_mode: "strict".to_owned(),
    };
    assert_eq!(preview_patch.workspace_root, "E:/workspace");
    assert_eq!(preview_patch.expected_files, vec!["src/lib.rs"]);
    assert_eq!(preview_patch.apply_mode, "strict");

    let parse_patch = ParsePatchRequest {
        workspace_root: preview_patch.workspace_root.clone(),
        patch: preview_patch.patch.clone(),
    };
    assert!(parse_patch.patch.contains("@@ -1 +1 @@"));

    let readonly_git = ReadonlyGitRequest {
        workspace_root: "E:/workspace".to_owned(),
        working_directory: "E:/workspace".to_owned(),
        include_branch: true,
        max_count: 20,
        scope: zen_agent_domain::ReadonlyGitDiffScope::WorkingTree,
        query_kind: ReadonlyGitQueryKind::Diff,
        ref_name: Some("HEAD".to_owned()),
        pathspecs: vec!["src/lib.rs".to_owned()],
        max_output_bytes: 8192,
    };
    assert_eq!(readonly_git.query_kind, ReadonlyGitQueryKind::Diff);
    assert_eq!(readonly_git.ref_name.as_deref(), Some("HEAD"));
    assert_eq!(readonly_git.pathspecs, vec!["src/lib.rs"]);
    assert_eq!(readonly_git.max_output_bytes, 8192);
    assert_eq!(readonly_git.working_directory, "E:/workspace");
    assert!(readonly_git.include_branch);
    assert_eq!(readonly_git.max_count, 20);
    assert_eq!(
        readonly_git.scope,
        zen_agent_domain::ReadonlyGitDiffScope::WorkingTree
    );
}

#[tokio::test]
async fn new_readonly_git_output_port_stays_unavailable_without_implementation() {
    let tools: &dyn ReadonlyGitPort = &FakeCoderTools;
    let request = ReadonlyGitRequest {
        workspace_root: "E:/workspace".into(),
        working_directory: "E:/workspace".into(),
        query_kind: ReadonlyGitQueryKind::Status,
        ref_name: None,
        pathspecs: vec![],
        max_output_bytes: 65_536,
        include_branch: true,
        max_count: 20,
        scope: zen_agent_domain::ReadonlyGitDiffScope::WorkingTree,
    };
    assert_eq!(
        tools.query_output(request).await.unwrap_err().to_string(),
        "sandbox.backend_unavailable"
    );
}
