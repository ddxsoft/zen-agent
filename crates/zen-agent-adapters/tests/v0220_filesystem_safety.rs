#[path = "support/v0220_native_tool.rs"]
mod fixture;

#[cfg(windows)]
#[tokio::test]
async fn v0220_windows_junction_is_never_followed() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    std::fs::write(
        outside.path().join("secret.txt"),
        "V0220_SYNTHETIC_SECRET=needle",
    )?;
    let junction = root.path().join("alias");
    assert!(junction.starts_with(root.path()));
    let created = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(outside.path())
        .output()?;
    anyhow::ensure!(
        created.status.success(),
        "junction fixture could not be created"
    );
    for (tool, input) in [
        (
            "native.fs.read",
            serde_json::json!({"path":"alias/secret.txt"}),
        ),
        (
            "native.fs.write",
            serde_json::json!({"path":"alias/secret.txt","content":"changed"}),
        ),
        ("native.fs.list", serde_json::json!({"path":"alias"})),
        (
            "native.fs.glob",
            serde_json::json!({"path":"alias","pattern":"**/*"}),
        ),
    ] {
        assert!(fixture::call(root.path(), tool, input).await.is_err());
    }
    let result = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"needle"}),
    )
    .await?;
    assert_eq!(result["skipped_link_count"], 1);
    assert!(!result.to_string().contains("V0220_SYNTHETIC_SECRET"));
    assert_eq!(
        std::fs::read_to_string(outside.path().join("secret.txt"))?,
        "V0220_SYNTHETIC_SECRET=needle"
    );
    Ok(())
}

#[tokio::test]
async fn v0220_links_are_rejected_by_direct_and_recursive_access() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    std::fs::write(
        outside.path().join("secret.txt"),
        "V0220_SYNTHETIC_SECRET=needle",
    )?;
    #[cfg(unix)]
    let created = std::os::unix::fs::symlink(outside.path(), root.path().join("alias"));
    #[cfg(windows)]
    let created = std::os::windows::fs::symlink_dir(outside.path(), root.path().join("alias"));
    if let Err(error) = created {
        #[cfg(windows)]
        if error.raw_os_error() == Some(1314) {
            eprintln!("SKIP symlink fixture: Windows privilege is unavailable");
            return Ok(());
        }
        return Err(error.into());
    }
    for (tool, input) in [
        (
            "native.fs.read",
            serde_json::json!({"path":"alias/secret.txt"}),
        ),
        (
            "native.fs.write",
            serde_json::json!({"path":"alias/secret.txt","content":"changed"}),
        ),
        ("native.fs.list", serde_json::json!({"path":"alias"})),
        (
            "native.fs.glob",
            serde_json::json!({"path":"alias","pattern":"**/*"}),
        ),
    ] {
        assert!(
            fixture::call(root.path(), tool, input).await.is_err(),
            "{tool}"
        );
    }
    let result = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"needle"}),
    )
    .await?;
    assert!(!result.to_string().contains("V0220_SYNTHETIC_SECRET"));
    assert_eq!(
        std::fs::read_to_string(outside.path().join("secret.txt"))?,
        "V0220_SYNTHETIC_SECRET=needle"
    );
    Ok(())
}

#[tokio::test]
async fn v0220_normal_hidden_sibling_and_new_preview_remain_usable() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    std::fs::create_dir(root.path().join("sub"))?;
    std::fs::write(root.path().join(".editorconfig"), "normal")?;
    let result = fixture::call_in_directory(
        root.path(),
        &root.path().join("sub"),
        "native.fs.read",
        serde_json::json!({"path":"../.editorconfig"}),
    )
    .await?;
    assert_eq!(result["content"], "normal");
    let preview = zen_agent_adapters::preview_native_fs_edit(
        root.path(),
        zen_agent_adapters::NativeFsEditInput {
            path: "new/note.txt".into(),
            old_text: "".into(),
            new_text: "created".into(),
            expected_hash: None,
            create_if_missing: true,
        },
    )?;
    assert!(!root.path().join("new").exists());
    assert_eq!(preview.after_content, "created");
    assert!(fixture::call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"note.txt:secret"})
    )
    .await
    .is_err());
    Ok(())
}

#[tokio::test]
async fn v0220_recursive_grep_never_returns_environment_content() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    std::fs::create_dir(root.path().join("config"))?;
    std::fs::write(root.path().join(".env"), "V0220_SYNTHETIC_SECRET=needle\n")?;
    std::fs::write(
        root.path().join("config/.env"),
        "V0220_SYNTHETIC_SECRET=needle\n",
    )?;
    std::fs::write(root.path().join("notes.txt"), "needle public\n")?;
    let result = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"needle","path":"."}),
    )
    .await?;
    assert!(!result.to_string().contains("V0220_SYNTHETIC_SECRET"));
    assert!(result.to_string().contains("needle public"));
    for tool in ["native.fs.list", "native.fs.glob"] {
        let input = if tool.ends_with("glob") {
            serde_json::json!({"pattern":"**/*"})
        } else {
            serde_json::json!({"path":".","max_depth":3})
        };
        assert!(!fixture::call(root.path(), tool, input)
            .await?
            .to_string()
            .contains(".env"));
    }
    assert!(fixture::call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"config/.env"})
    )
    .await
    .is_err());
    Ok(())
}

#[tokio::test]
async fn v0220_hardlink_alias_cannot_read_or_modify_credentials() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join(".env"), "V0220_SYNTHETIC_SECRET")?;
    std::fs::hard_link(root.path().join(".env"), root.path().join("public.txt"))?;
    assert!(fixture::call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"public.txt"})
    )
    .await
    .is_err());
    assert!(fixture::call(
        root.path(),
        "native.fs.write",
        serde_json::json!({"path":"public.txt","content":"changed"})
    )
    .await
    .is_err());
    let edit=fixture::call(root.path(),"native.fs.edit",serde_json::json!({"path":"public.txt","old_text":"V0220_SYNTHETIC_SECRET","new_text":"changed"})).await?;
    assert_eq!(edit["status"], "failed");
    let patch=fixture::call(root.path(),"native.fs.patch",serde_json::json!({"patch":"*** Begin Patch\n*** Update File: public.txt\n@@\n-V0220_SYNTHETIC_SECRET\n+changed\n*** End Patch"})).await?;
    assert_eq!(patch["status"], "failed");
    assert_eq!(
        std::fs::read_to_string(root.path().join(".env"))?,
        "V0220_SYNTHETIC_SECRET"
    );
    Ok(())
}
