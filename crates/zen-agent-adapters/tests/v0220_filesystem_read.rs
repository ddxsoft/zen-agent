#[path = "support/v0220_native_tool.rs"]
mod fixture;

#[tokio::test]
async fn v0220_pages_validate_limits_offsets_eof_and_changed_versions() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("notes.txt"), "a中😀z")?;
    for maximum in [3, 65_537] {
        assert!(fixture::call(
            root.path(),
            "native.fs.read",
            serde_json::json!({"path":"notes.txt","max_bytes":maximum})
        )
        .await
        .is_err());
    }
    let first = fixture::call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"notes.txt","max_bytes":4}),
    )
    .await?;
    assert_eq!(first["content"], "a中");
    assert_eq!(first["next_offset_bytes"], 4);
    for offset in [2, 99] {
        assert!(fixture::call(
            root.path(),
            "native.fs.read",
            serde_json::json!({"path":"notes.txt","offset_bytes":offset})
        )
        .await
        .is_err());
    }
    let eof = fixture::call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"notes.txt","offset_bytes":9}),
    )
    .await?;
    assert_eq!(eof["content"], "");
    assert!(eof["next_offset_bytes"].is_null());
    std::fs::write(root.path().join("notes.txt"), "changed and longer")?;
    let error = fixture::call(root.path(), "native.fs.read", serde_json::json!({"path":"notes.txt","offset_bytes":4,"expected_version":first["file_version"]})).await.expect_err("stale page");
    assert!(error.to_string().contains("fs.resource_changed"));
    std::fs::write(root.path().join("bad.txt"), [0xff])?;
    assert!(fixture::call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"bad.txt"})
    )
    .await
    .is_err());
    std::fs::write(root.path().join("empty.txt"), [])?;
    assert_eq!(
        fixture::call(
            root.path(),
            "native.fs.read",
            serde_json::json!({"path":"empty.txt"})
        )
        .await?["bytes"],
        0
    );
    Ok(())
}

#[test]
fn v0220_oversized_mutations_are_rejected_without_writing() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let original = "x".repeat(262_145);
    std::fs::write(root.path().join("large.txt"), &original)?;
    assert!(zen_agent_adapters::preview_native_fs_edit(
        root.path(),
        zen_agent_adapters::NativeFsEditInput {
            path: "large.txt".into(),
            old_text: "x".into(),
            new_text: "z".into(),
            expected_hash: None,
            create_if_missing: false,
        }
    )
    .is_err());
    assert_eq!(
        std::fs::read_to_string(root.path().join("large.txt"))?,
        original
    );
    Ok(())
}

#[tokio::test]
async fn v0220_read_continues_without_losing_a_unicode_character() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let original = format!("{}中😀", "a".repeat(65_535));
    std::fs::write(root.path().join("large.txt"), &original)?;
    let first = fixture::call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"large.txt"}),
    )
    .await?;
    let next = first["next_offset_bytes"].as_u64().expect("continuation");
    let second = fixture::call(root.path(), "native.fs.read", serde_json::json!({"path":"large.txt","offset_bytes":next,"expected_version":first["file_version"]})).await?;
    assert_eq!(
        format!(
            "{}{}",
            first["content"].as_str().unwrap(),
            second["content"].as_str().unwrap()
        ),
        original
    );
    assert!(second["next_offset_bytes"].is_null());
    Ok(())
}

#[tokio::test]
async fn v0220_read_budget_counts_serialized_json_and_keeps_continuation() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let original = "\"\\\n".repeat(20_000);
    std::fs::write(root.path().join("escaped.txt"), &original)?;
    let mut offset = 0;
    let mut combined = String::new();
    loop {
        let page = fixture::call(
            root.path(),
            "native.fs.read",
            serde_json::json!({"path":"escaped.txt","offset_bytes":offset}),
        )
        .await?;
        assert!(serde_json::to_vec(&page)?.len() <= 65_536);
        let content = page["content"].as_str().expect("content");
        assert_eq!(page["returned_bytes"].as_u64(), Some(content.len() as u64));
        combined.push_str(content);
        match page["next_offset_bytes"].as_u64() {
            Some(next) => {
                assert!(next > offset);
                offset = next;
            }
            None => break,
        }
    }
    assert_eq!(combined, original);
    Ok(())
}
