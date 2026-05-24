use anyhow::Result;
use zen_agent_adapters::{
    apply_native_fs_edit, preview_native_fs_edit, NativeFsEditApplyContext, NativeFsEditInput,
};
use zen_agent_domain::{CoderMutationReasonCode, CoderMutationStatus};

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

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
