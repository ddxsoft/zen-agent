#[path = "support/repository.rs"]
mod repository;
use anyhow::Result;
use zen_agent_domain::{
    ReadonlyGitDiffScope, ReadonlyGitQueryKind, ReadonlyGitQueryWire, READONLY_GIT_QUERY_REVISION,
};
use zen_agent_git_query::{encode_reply, query_at};
fn query(kind: ReadonlyGitQueryKind) -> ReadonlyGitQueryWire {
    ReadonlyGitQueryWire {
        schema_revision: READONLY_GIT_QUERY_REVISION.into(),
        query_kind: kind,
        ref_name: None,
        pathspecs: vec![],
        include_branch: true,
        max_count: 20,
        scope: ReadonlyGitDiffScope::WorkingTree,
        max_output_bytes: 65_536,
    }
}
#[test]
fn v0220_worker_status_reports_staged_modified_and_untracked_without_sensitive_paths() -> Result<()>
{
    let root = repository::ordinary_fixture()?;
    let result = query_at(root.path(), query(ReadonlyGitQueryKind::Status))?;
    assert!(result.output_text.contains("main"));
    for record in [" M notes.txt", "A  staged.txt", "?? untracked.txt"] {
        assert!(result.output_text.contains(record), "{record}");
    }
    assert!(!String::from_utf8(encode_reply(&result, 65_536)?)?.contains(".env"));
    Ok(())
}
#[test]
fn v0220_worker_log_and_show_path_match_known_commit() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    let log = query_at(root.path(), query(ReadonlyGitQueryKind::Log))?;
    assert!(log.output_text.contains("baseline"));
    let mut input = query(ReadonlyGitQueryKind::Show);
    input.ref_name = Some("HEAD".into());
    input.pathspecs = vec!["notes.txt".into()];
    assert_eq!(query_at(root.path(), input)?.output_text, "hello\n");
    Ok(())
}
#[test]
fn v0220_worker_diff_scopes_are_distinct_and_literal_filtered() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    let working = query_at(root.path(), query(ReadonlyGitQueryKind::Diff))?;
    assert!(
        working.output_text.contains("-hello\n")
            && working.output_text.contains("+hello changed\n")
    );
    assert!(!working.output_text.contains("staged content"));
    let mut staged = query(ReadonlyGitQueryKind::Diff);
    staged.scope = ReadonlyGitDiffScope::Staged;
    let staged = query_at(root.path(), staged)?;
    assert!(staged.output_text.contains("+staged content\n"));
    assert!(!staged.output_text.contains("hello changed"));
    Ok(())
}
#[test]
fn v0220_worker_show_filters_sensitive_history_before_raw_reply() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    let mut input = query(ReadonlyGitQueryKind::Show);
    input.ref_name = Some("HEAD".into());
    let output = query_at(root.path(), input.clone())?;
    let raw = String::from_utf8(encode_reply(&output, 65_536)?)?;
    assert!(raw.contains("baseline"));
    assert!(!raw.contains("V0220_SYNTHETIC_HISTORY_SECRET") && !raw.contains(".env"));
    assert!(output.filtered_path_count > 0);
    input.pathspecs = vec![".env".into()];
    assert!(query_at(root.path(), input).is_err());
    Ok(())
}

#[test]
fn v0220_worker_ignore_rules_hide_only_untracked_files() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    std::fs::write(
        root.path().join(".gitignore"),
        "ignored/\n*.cache\n!keep.cache\nnotes.txt\n",
    )?;
    std::fs::create_dir(root.path().join("ignored"))?;
    std::fs::write(root.path().join("ignored/hidden.txt"), "ignored\n")?;
    std::fs::write(root.path().join("skip.cache"), "skip\n")?;
    std::fs::write(root.path().join("keep.cache"), "keep\n")?;
    let result = query_at(root.path(), query(ReadonlyGitQueryKind::Status))?;
    assert!(
        !result.output_text.contains("hidden.txt") && !result.output_text.contains("skip.cache")
    );
    assert!(
        result.output_text.contains("keep.cache") && result.output_text.contains(" M notes.txt")
    );
    Ok(())
}
#[test]
fn v0220_worker_literal_refs_require_full_ids_and_reject_branch_tag_ambiguity() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    repository::git(root.path(), &["branch", "same"])?;
    repository::git(root.path(), &["tag", "same"])?;
    let mut input = query(ReadonlyGitQueryKind::Show);
    input.ref_name = Some("same".into());
    input.pathspecs = vec!["notes.txt".into()];
    assert_eq!(
        query_at(root.path(), input.clone())?.summary.state,
        zen_agent_domain::ReadonlyGitOutputState::InvalidRef
    );
    input.ref_name = Some("refs/heads/same".into());
    assert_eq!(query_at(root.path(), input.clone())?.output_text, "hello\n");
    let id = repository::git(root.path(), &["rev-parse", "HEAD"])?;
    input.ref_name = Some(id.clone());
    assert_eq!(query_at(root.path(), input.clone())?.output_text, "hello\n");
    input.ref_name = Some(id[..8].into());
    assert_eq!(
        query_at(root.path(), input)?.summary.state,
        zen_agent_domain::ReadonlyGitOutputState::InvalidRef
    );
    Ok(())
}
#[test]
fn v0220_worker_rejects_unsafe_repository_features_before_helpers() -> Result<()> {
    for hostile in [
        "[include]\npath=missing-secret-config\n",
        "[filter \"evil\"]\nprocess=touch marker\n",
        "[core]\nfsmonitor=touch marker\n",
        "[remote \"origin\"]\npromisor=true\n",
    ] {
        let root = repository::ordinary_fixture()?;
        let mut config = std::fs::read(root.path().join(".git/config"))?;
        config.extend_from_slice(hostile.as_bytes());
        std::fs::write(root.path().join(".git/config"), config)?;
        let output = query_at(root.path(), query(ReadonlyGitQueryKind::Status))?;
        assert_eq!(
            output.summary.state,
            zen_agent_domain::ReadonlyGitOutputState::Unsupported
        );
        assert!(!root.path().join("marker").exists());
        assert!(!serde_json::to_string(&output)?.contains("missing-secret"));
    }
    let root = repository::ordinary_fixture()?;
    std::fs::write(
        root.path().join(".git/objects/info/alternates"),
        "../missing\n",
    )?;
    assert_eq!(
        query_at(root.path(), query(ReadonlyGitQueryKind::Log))?
            .summary
            .state,
        zen_agent_domain::ReadonlyGitOutputState::Unsupported
    );
    Ok(())
}
#[test]
fn v0220_worker_json_budget_accounts_for_escaping_and_preserves_valid_utf8() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    std::fs::write(root.path().join("notes.txt"), "中文\"\\\t\n".repeat(5000))?;
    repository::git(root.path(), &["add", "--", "notes.txt"])?;
    repository::git(
        root.path(),
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "long text",
        ],
    )?;
    let mut input = query(ReadonlyGitQueryKind::Show);
    input.ref_name = Some("HEAD".into());
    input.pathspecs = vec!["notes.txt".into()];
    input.max_output_bytes = 1024;
    let output = query_at(root.path(), input.clone())?;
    let bytes = encode_reply(&output, 1024)?;
    assert!(bytes.len() <= 1024);
    assert!(output.summary.truncated);
    assert!(output.original_bytes_exact);
    assert!(output.summary.original_bytes > output.summary.output_bytes);
    let _: zen_agent_domain::ReadonlyGitQueryOutput = serde_json::from_slice(&bytes)?;
    input.max_output_bytes = 1;
    assert_eq!(
        query_at(root.path(), input).unwrap_err().to_string(),
        "git.output_budget_too_small"
    );
    Ok(())
}
#[test]
fn v0220_worker_binary_large_blob_and_unborn_head_have_explicit_results() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    std::fs::write(root.path().join("notes.txt"), b"a\0b\xff")?;
    let diff = query_at(root.path(), query(ReadonlyGitQueryKind::Diff))?;
    assert!(diff.output_text.contains("Binary or non-UTF-8"));
    std::fs::write(root.path().join("notes.txt"), vec![b'x'; 1024 * 1024 + 1])?;
    assert_eq!(
        query_at(root.path(), query(ReadonlyGitQueryKind::Diff))?
            .summary
            .state,
        zen_agent_domain::ReadonlyGitOutputState::BudgetExceeded
    );
    let empty = tempfile::tempdir()?;
    std::fs::write(empty.path().join("empty-config"), "")?;
    repository::git(empty.path(), &["init", "--initial-branch=main"])?;
    let status = query_at(empty.path(), query(ReadonlyGitQueryKind::Status))?;
    assert_eq!(
        status.summary.state,
        zen_agent_domain::ReadonlyGitOutputState::Ready
    );
    assert!(status.output_text.contains("main"));
    let log = query_at(empty.path(), query(ReadonlyGitQueryKind::Log))?;
    assert_eq!(
        log.summary.reason_code,
        Some(zen_agent_domain::CoderMutationReasonCode::GitUnbornHead)
    );
    Ok(())
}
#[test]
fn v0220_worker_filtered_missing_workfile_is_never_reported_as_deleted() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    std::fs::remove_file(root.path().join(".env"))?;
    let status = query_at(root.path(), query(ReadonlyGitQueryKind::Status))?;
    assert!(!status.output_text.contains(".env"));
    assert!(status.filtered_path_count > 0);
    let mut diff = query(ReadonlyGitQueryKind::Diff);
    diff.scope = ReadonlyGitDiffScope::Staged;
    assert!(!query_at(root.path(), diff)?.output_text.contains(".env"));
    Ok(())
}
#[test]
fn v0220_worker_preserves_all_fixture_inputs_on_success_and_rejection() -> Result<()> {
    use sha2::{Digest, Sha256};
    fn hashes(root: &std::path::Path) -> Result<Vec<(std::path::PathBuf, String)>> {
        let mut pending = vec![root.to_path_buf()];
        let mut result = vec![];
        while let Some(path) = pending.pop() {
            for entry in std::fs::read_dir(path)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    pending.push(entry.path());
                } else {
                    result.push((
                        entry.path().strip_prefix(root)?.to_path_buf(),
                        format!("{:x}", Sha256::digest(std::fs::read(entry.path())?)),
                    ));
                }
            }
        }
        result.sort();
        Ok(result)
    }
    let root = repository::ordinary_fixture()?;
    let before = hashes(root.path())?;
    for kind in [
        ReadonlyGitQueryKind::Status,
        ReadonlyGitQueryKind::Log,
        ReadonlyGitQueryKind::Diff,
        ReadonlyGitQueryKind::Show,
    ] {
        let mut input = query(kind);
        if kind == ReadonlyGitQueryKind::Show {
            input.ref_name = Some("HEAD".into());
        }
        query_at(root.path(), input)?;
    }
    let mut bad = query(ReadonlyGitQueryKind::Show);
    bad.ref_name = Some("HEAD~1".into());
    assert!(query_at(root.path(), bad).is_err());
    assert_eq!(hashes(root.path())?, before);
    Ok(())
}

#[test]
fn v0220_worker_large_text_keeps_a_nonempty_utf8_prefix() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    let text = "中文内容".repeat(30_000);
    std::fs::write(root.path().join("notes.txt"), &text)?;
    repository::git(root.path(), &["add", "--", "notes.txt"])?;
    repository::git(
        root.path(),
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "large text",
        ],
    )?;
    let mut input = query(ReadonlyGitQueryKind::Show);
    input.ref_name = Some("HEAD".into());
    input.pathspecs = vec!["notes.txt".into()];
    let result = query_at(root.path(), input)?;
    assert!(!result.output_text.is_empty());
    assert!(text.starts_with(&result.output_text));
    assert!(result.summary.truncated && result.original_bytes_exact);
    assert_eq!(result.summary.original_bytes, text.len() as u64);
    assert!(encode_reply(&result, 65_536)?.len() <= 65_536);
    Ok(())
}

#[test]
fn v0220_worker_uses_sealed_worktree_modes_for_status_and_diff() -> Result<()> {
    let root = repository::ordinary_fixture()?;
    repository::git(root.path(), &["config", "core.filemode", "true"])?;
    std::fs::write(root.path().join("notes.txt"), "hello\n")?;
    std::fs::write(
        root.path().join(".git/zen-agent-filemodes.json"),
        serde_json::to_vec(
            &serde_json::json!({"schema_revision":"v0.22.0-git-filemodes-v1", "files":{"notes.txt":true,"staged.txt":false,"untracked.txt":false,"empty-config":false}}),
        )?,
    )?;
    let status = query_at(root.path(), query(ReadonlyGitQueryKind::Status))?;
    assert!(status.output_text.contains(" M notes.txt"));
    let diff = query_at(root.path(), query(ReadonlyGitQueryKind::Diff))?;
    assert!(diff
        .output_text
        .contains("old mode 100644\nnew mode 100755"));
    repository::git(root.path(), &["config", "core.filemode", "false"])?;
    assert!(!query_at(root.path(), query(ReadonlyGitQueryKind::Status))?
        .output_text
        .contains("notes.txt"));
    Ok(())
}
