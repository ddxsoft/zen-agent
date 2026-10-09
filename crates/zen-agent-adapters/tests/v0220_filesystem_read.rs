#[path = "support/v0220_native_tool.rs"]
mod fixture;

#[tokio::test]
async fn v0220_patch_cannot_grow_a_file_past_the_complete_content_budget() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let content = format!("a\n{}", "x\n".repeat(131071));
    assert_eq!(content.len(), 262144);
    std::fs::write(root.path().join("note.txt"), &content)?;
    let result=fixture::call(root.path(),"native.fs.patch",serde_json::json!({"patch":"*** Begin Patch\n*** Update File: note.txt\n@@\n-a\n+b\n+z\n*** End Patch"})).await?;
    assert_eq!(result["status"], "failed");
    assert_eq!(
        std::fs::read_to_string(root.path().join("note.txt"))?,
        content
    );
    Ok(())
}

#[tokio::test]
async fn v0220_compacted_read_keeps_a_cursor_for_the_returned_utf8_prefix() -> anyhow::Result<()> {
    use zen_agent_adapters::{
        bounded_sanitized_tool_output_projection, reduce_tool_output_projection,
    };
    let root = tempfile::tempdir()?;
    let original = "中😀\"\\\n".repeat(4000);
    std::fs::write(root.path().join("notes.txt"), &original)?;
    let result = fixture::call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"notes.txt"}),
    )
    .await?;
    let policy = zen_agent_domain::ContextReductionPolicy {
        new_reduction_stages_enabled: true,
        tool_result_budget_bytes: 2048,
        deterministic_tool_rules_enabled: false,
        prefer_markdown_tool_output: true,
        ..Default::default()
    };
    let compacted =
        reduce_tool_output_projection("native.fs.read", &result.to_string(), &policy)?.2;
    for text in [
        compacted,
        bounded_sanitized_tool_output_projection(&result.to_string(), 2048),
    ] {
        assert!(text.len() <= 2048);
        let value: serde_json::Value = serde_json::from_str(&text)?;
        let prefix = value["content"].as_str().expect("read content");
        assert!(!prefix.is_empty());
        assert!(original.starts_with(prefix));
        assert_eq!(value["returned_bytes"], prefix.len());
        assert_eq!(value["next_offset_bytes"], prefix.len());
        assert_eq!(value["file_version"], result["file_version"]);
        let remainder=fixture::call(root.path(),"native.fs.read",serde_json::json!({"path":"notes.txt","offset_bytes":prefix.len(),"expected_version":value["file_version"]})).await?;
        assert!(original[prefix.len()..].starts_with(remainder["content"].as_str().unwrap()));
    }
    Ok(())
}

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
