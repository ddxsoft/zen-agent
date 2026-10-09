use anyhow::Result;
use zen_agent_adapters::{
    apply_native_fs_edit, apply_native_fs_patch, parse_native_fs_patch, preview_native_fs_edit,
    preview_native_fs_patch, NativeFsEditApplyContext, NativeFsEditInput,
    NativeFsPatchApplyContext, NativeFsPatchInput,
};
use zen_agent_domain::{CoderMutationReasonCode, CoderMutationStatus};

#[test]
fn v0220_nested_sensitive_edit_preview_is_rejected() -> Result<()> {
    let workspace = unique_workspace("nested-env-preview")?;
    std::fs::create_dir_all(workspace.join("config"))?;
    std::fs::write(workspace.join("config/.env"), "SYNTHETIC=old")?;
    let error = preview_native_fs_edit(
        &workspace,
        NativeFsEditInput {
            path: "config/.env".into(),
            old_text: "old".into(),
            new_text: "new".into(),
            expected_hash: None,
            create_if_missing: false,
        },
    )
    .expect_err("nested environment file must be protected");
    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPathSensitive.as_str()));
    Ok(())
}

#[test]
fn native_fs_edit_preview_is_side_effect_free() -> Result<()> {
    let workspace = unique_workspace("edit-preview")?;
    let file = workspace.join("note.txt");
    std::fs::write(&file, "hello world")?;

    let preview = preview_native_fs_edit(
        &workspace,
        NativeFsEditInput {
            path: "note.txt".to_owned(),
            old_text: "world".to_owned(),
            new_text: "agent".to_owned(),
            expected_hash: None,
            create_if_missing: false,
        },
    )?;

    assert_eq!(
        preview.preview.status,
        CoderMutationStatus::ApprovalRequired
    );
    assert_eq!(std::fs::read_to_string(&file)?, "hello world");
    assert!(preview.preview.diff.summary.contains("note.txt"));
    assert!(preview.preview.rollback_hint.is_some());
    Ok(())
}

#[test]
fn native_fs_edit_preview_rejects_outside_workspace_path() -> Result<()> {
    let workspace = unique_workspace("edit-outside")?;
    let error = preview_native_fs_edit(
        &workspace,
        NativeFsEditInput {
            path: "../outside.txt".to_owned(),
            old_text: "old".to_owned(),
            new_text: "new".to_owned(),
            expected_hash: None,
            create_if_missing: false,
        },
    )
    .expect_err("outside path should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPathOutsideWorkspace.as_str()));
    Ok(())
}

#[test]
fn native_fs_edit_preview_rejects_sensitive_path() -> Result<()> {
    let workspace = unique_workspace("edit-sensitive")?;
    std::fs::write(workspace.join(".env"), "TOKEN=1")?;
    let error = preview_native_fs_edit(
        &workspace,
        NativeFsEditInput {
            path: ".env".to_owned(),
            old_text: "TOKEN=1".to_owned(),
            new_text: "TOKEN=2".to_owned(),
            expected_hash: None,
            create_if_missing: false,
        },
    )
    .expect_err("sensitive path should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPathSensitive.as_str()));
    Ok(())
}

#[test]
fn native_fs_edit_preview_rejects_missing_old_text() -> Result<()> {
    let workspace = unique_workspace("edit-missing")?;
    std::fs::write(workspace.join("note.txt"), "hello world")?;
    let error = preview_native_fs_edit(
        &workspace,
        NativeFsEditInput {
            path: "note.txt".to_owned(),
            old_text: "absent".to_owned(),
            new_text: "new".to_owned(),
            expected_hash: None,
            create_if_missing: false,
        },
    )
    .expect_err("missing old text should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsEditOldTextNotFound.as_str()));
    Ok(())
}

#[test]
fn native_fs_edit_preview_rejects_ambiguous_old_text() -> Result<()> {
    let workspace = unique_workspace("edit-ambiguous")?;
    std::fs::write(workspace.join("note.txt"), "same same")?;
    let error = preview_native_fs_edit(
        &workspace,
        NativeFsEditInput {
            path: "note.txt".to_owned(),
            old_text: "same".to_owned(),
            new_text: "new".to_owned(),
            expected_hash: None,
            create_if_missing: false,
        },
    )
    .expect_err("ambiguous old text should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsEditOldTextAmbiguous.as_str()));
    Ok(())
}

#[test]
fn native_fs_edit_apply_rejects_stale_content() -> Result<()> {
    let workspace = unique_workspace("edit-stale")?;
    let file = workspace.join("note.txt");
    std::fs::write(&file, "hello world")?;
    let preview = preview_native_fs_edit(
        &workspace,
        NativeFsEditInput {
            path: "note.txt".to_owned(),
            old_text: "world".to_owned(),
            new_text: "agent".to_owned(),
            expected_hash: None,
            create_if_missing: false,
        },
    )?;
    std::fs::write(&file, "hello changed")?;

    let error = apply_native_fs_edit(
        &workspace,
        NativeFsEditApplyContext {
            input: NativeFsEditInput {
                path: "note.txt".to_owned(),
                old_text: "world".to_owned(),
                new_text: "agent".to_owned(),
                expected_hash: Some(preview.before_hash),
                create_if_missing: false,
            },
            approval_id: Some("approval-1".to_owned()),
        },
    )
    .expect_err("stale content should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsEditStaleContent.as_str()));
    assert_eq!(std::fs::read_to_string(&file)?, "hello changed");
    Ok(())
}

#[test]
fn native_fs_edit_apply_writes_after_approval_context() -> Result<()> {
    let workspace = unique_workspace("edit-apply")?;
    let file = workspace.join("note.txt");
    std::fs::write(&file, "hello world")?;

    let outcome = apply_native_fs_edit(
        &workspace,
        NativeFsEditApplyContext {
            input: NativeFsEditInput {
                path: "note.txt".to_owned(),
                old_text: "world".to_owned(),
                new_text: "agent".to_owned(),
                expected_hash: None,
                create_if_missing: false,
            },
            approval_id: Some("approval-1".to_owned()),
        },
    )?;

    assert_eq!(outcome.status, CoderMutationStatus::Applied);
    assert_eq!(outcome.approval_id.as_deref(), Some("approval-1"));
    assert_eq!(std::fs::read_to_string(&file)?, "hello agent");
    assert!(outcome.changed_files[0].before_hash.is_some());
    assert!(outcome.changed_files[0].after_hash.is_some());
    assert!(outcome.rollback_hint.is_some());
    Ok(())
}

#[test]
fn native_fs_patch_parser_accepts_single_file_unified_diff() -> Result<()> {
    let workspace = unique_workspace("patch-parser-single")?;
    let parsed = parse_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n".to_owned(),
            expected_files: vec!["src/lib.rs".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )?;

    assert_eq!(parsed.files.len(), 1);
    assert_eq!(parsed.files[0].path, "src/lib.rs");
    assert_eq!(parsed.files[0].hunks.len(), 1);
    assert_eq!(parsed.diff.tool_name, "native.fs.patch");
    assert_eq!(parsed.diff.changed_files[0].path, "src/lib.rs");
    assert_eq!(parsed.diff.changed_files[0].changed_lines, 2);
    Ok(())
}

#[test]
fn native_fs_patch_parser_accepts_multi_file_unified_diff() -> Result<()> {
    let workspace = unique_workspace("patch-parser-multi")?;
    let parsed = parse_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -2 +2 @@\n-main_old\n+main_new\n"
                .to_owned(),
            expected_files: vec!["src/lib.rs".to_owned(), "src/main.rs".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )?;

    assert_eq!(parsed.files.len(), 2);
    assert_eq!(parsed.files[0].path, "src/lib.rs");
    assert_eq!(parsed.files[1].path, "src/main.rs");
    assert!(parsed.diff.summary.contains("2 files"));
    Ok(())
}

#[test]
fn native_fs_patch_parser_rejects_invalid_diff() -> Result<()> {
    let workspace = unique_workspace("patch-parser-invalid")?;
    let error = parse_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "not a unified diff".to_owned(),
            expected_files: Vec::new(),
            apply_mode: "strict".to_owned(),
        },
    )
    .expect_err("invalid diff should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
    Ok(())
}

#[test]
fn native_fs_patch_parser_rejects_binary_patch() -> Result<()> {
    let workspace = unique_workspace("patch-parser-binary")?;
    let error = parse_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "diff --git a/image.png b/image.png\nBinary files a/image.png and b/image.png differ\n"
                .to_owned(),
            expected_files: vec!["image.png".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )
    .expect_err("binary patch should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPatchUnsupportedBinary.as_str()));
    Ok(())
}

#[test]
fn native_fs_patch_parser_rejects_rename_or_delete() -> Result<()> {
    let workspace = unique_workspace("patch-parser-rename")?;
    let rename_error = parse_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "diff --git a/old.rs b/new.rs\nrename from old.rs\nrename to new.rs\n"
                .to_owned(),
            expected_files: Vec::new(),
            apply_mode: "strict".to_owned(),
        },
    )
    .expect_err("rename patch should fail");
    assert!(rename_error
        .to_string()
        .contains(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));

    let delete_error = parse_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "--- a/src/lib.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-old\n".to_owned(),
            expected_files: vec!["src/lib.rs".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )
    .expect_err("delete patch should fail");
    assert!(delete_error
        .to_string()
        .contains(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
    Ok(())
}

#[test]
fn native_fs_patch_parser_rejects_outside_workspace_paths() -> Result<()> {
    let workspace = unique_workspace("patch-parser-outside")?;
    let error = parse_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "--- a/../outside.rs\n+++ b/../outside.rs\n@@ -1 +1 @@\n-old\n+new\n".to_owned(),
            expected_files: vec!["../outside.rs".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )
    .expect_err("outside path should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPathOutsideWorkspace.as_str()));
    Ok(())
}

#[test]
fn native_fs_patch_parser_rejects_sensitive_paths() -> Result<()> {
    let workspace = unique_workspace("patch-parser-sensitive")?;
    let error = parse_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "--- a/.env\n+++ b/.env\n@@ -1 +1 @@\n-OLD=1\n+OLD=2\n".to_owned(),
            expected_files: vec![".env".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )
    .expect_err("sensitive path should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPathSensitive.as_str()));
    Ok(())
}

#[test]
fn native_fs_patch_preview_is_side_effect_free() -> Result<()> {
    let workspace = unique_workspace("patch-preview")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "old\n")?;

    let preview = preview_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n".to_owned(),
            expected_files: vec!["src/lib.rs".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )?;

    assert_eq!(
        preview.preview.status,
        CoderMutationStatus::ApprovalRequired
    );
    assert_eq!(std::fs::read_to_string(&file)?, "old\n");
    assert_eq!(preview.preview.diff.changed_files[0].path, "src/lib.rs");
    assert!(preview.preview.rollback_hint.is_some());
    Ok(())
}

#[test]
fn native_fs_patch_preview_reports_changed_files_and_before_hashes() -> Result<()> {
    let workspace = unique_workspace("patch-preview-hashes")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "first\nsecond\n")?;

    let preview = preview_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-second\n+changed\n"
                .to_owned(),
            expected_files: vec!["src/lib.rs".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )?;

    let changed = &preview.preview.diff.changed_files[0];
    assert_eq!(changed.path, "src/lib.rs");
    assert!(changed
        .before_hash
        .as_deref()
        .unwrap()
        .starts_with("sha256:"));
    assert_eq!(changed.after_hash, None);
    assert!(preview.preview.path_safety[0].canonical_path.is_some());
    Ok(())
}

#[test]
fn native_fs_patch_apply_writes_after_approval_context() -> Result<()> {
    let workspace = unique_workspace("patch-apply")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "old\n")?;

    let outcome = apply_native_fs_patch(
        &workspace,
        NativeFsPatchApplyContext {
            input: NativeFsPatchInput {
                patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n".to_owned(),
                expected_files: vec!["src/lib.rs".to_owned()],
                apply_mode: "strict".to_owned(),
            },
            approval_id: Some("approval-patch".to_owned()),
        },
    )?;

    assert_eq!(outcome.status, CoderMutationStatus::Applied);
    assert_eq!(outcome.approval_id.as_deref(), Some("approval-patch"));
    assert_eq!(std::fs::read_to_string(&file)?, "new\n");
    assert!(outcome.changed_files[0].before_hash.is_some());
    assert!(outcome.changed_files[0].after_hash.is_some());
    assert!(outcome.rollback_hint.is_some());
    Ok(())
}

#[test]
fn native_fs_patch_apply_rejects_context_mismatch_without_write() -> Result<()> {
    let workspace = unique_workspace("patch-context-mismatch")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "actual\n")?;

    let error = apply_native_fs_patch(
        &workspace,
        NativeFsPatchApplyContext {
            input: NativeFsPatchInput {
                patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-expected\n+new\n"
                    .to_owned(),
                expected_files: vec!["src/lib.rs".to_owned()],
                apply_mode: "strict".to_owned(),
            },
            approval_id: Some("approval-patch".to_owned()),
        },
    )
    .expect_err("context mismatch should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPatchContextMismatch.as_str()));
    assert_eq!(std::fs::read_to_string(&file)?, "actual\n");
    Ok(())
}

#[test]
fn native_fs_patch_apply_rejects_stale_content_without_write() -> Result<()> {
    let workspace = unique_workspace("patch-stale")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "old\n")?;
    let preview = preview_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n".to_owned(),
            expected_files: vec!["src/lib.rs".to_owned()],
            apply_mode: "strict".to_owned(),
        },
    )?;
    std::fs::write(&file, "changed\n")?;

    let error = apply_native_fs_patch(
        &workspace,
        NativeFsPatchApplyContext {
            input: NativeFsPatchInput {
                patch: preview.input.patch,
                expected_files: vec!["src/lib.rs".to_owned()],
                apply_mode: "strict".to_owned(),
            },
            approval_id: Some("approval-patch".to_owned()),
        },
    )
    .expect_err("stale content should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPatchContextMismatch.as_str()));
    assert_eq!(std::fs::read_to_string(&file)?, "changed\n");
    Ok(())
}

#[test]
fn native_fs_patch_apply_rejects_oversized_patch() -> Result<()> {
    let workspace = unique_workspace("patch-oversized")?;
    let error = preview_native_fs_patch(
        &workspace,
        NativeFsPatchInput {
            patch: "x".repeat(70 * 1024),
            expected_files: Vec::new(),
            apply_mode: "strict".to_owned(),
        },
    )
    .expect_err("oversized patch should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPatchInvalidDiff.as_str()));
    Ok(())
}

#[test]
fn native_fs_patch_apply_rejects_sensitive_path_without_write() -> Result<()> {
    let workspace = unique_workspace("patch-sensitive-apply")?;
    std::fs::write(workspace.join(".env"), "OLD=1\n")?;
    let error = apply_native_fs_patch(
        &workspace,
        NativeFsPatchApplyContext {
            input: NativeFsPatchInput {
                patch: "--- a/.env\n+++ b/.env\n@@ -1 +1 @@\n-OLD=1\n+OLD=2\n".to_owned(),
                expected_files: vec![".env".to_owned()],
                apply_mode: "strict".to_owned(),
            },
            approval_id: Some("approval-patch".to_owned()),
        },
    )
    .expect_err("sensitive path should fail");

    assert!(error
        .to_string()
        .contains(CoderMutationReasonCode::FsPathSensitive.as_str()));
    assert_eq!(std::fs::read_to_string(workspace.join(".env"))?, "OLD=1\n");
    Ok(())
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
