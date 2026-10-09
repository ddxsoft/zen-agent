#[path = "support/v0220_native_tool.rs"]
mod fixture;

#[tokio::test]
async fn v0220_registry_declares_existing_optional_arguments() -> anyhow::Result<()> {
    use zen_agent_ports::ToolRegistryPort;
    let registry =
        zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    for (tool, fields) in [
        ("native.fs.write", vec!["create_dirs"]),
        ("native.fs.list", vec!["max_depth", "limit"]),
        ("native.fs.glob", vec!["path", "limit"]),
        (
            "native.fs.grep",
            vec![
                "path",
                "include",
                "case_sensitive",
                "context_lines",
                "limit",
                "max_file_bytes",
            ],
        ),
        ("native.fs.edit", vec!["expected_hash", "create_if_missing"]),
        ("native.fs.patch", vec!["expected_files", "apply_mode"]),
    ] {
        let spec = registry.get_tool(tool).await?.expect("native tool");
        for field in fields {
            assert!(
                spec.input_schema
                    .optional_fields
                    .iter()
                    .any(|item| item.name == field)
                    || spec
                        .input_schema
                        .raw_json_schema
                        .as_ref()
                        .is_some_and(|schema| schema["properties"].get(field).is_some()),
                "{tool} lacks {field}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn v0220_unknown_filesystem_argument_is_rejected() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("notes.txt"), "needle")?;
    assert!(fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"needle","unexpected":true})
    )
    .await
    .is_err());
    Ok(())
}
