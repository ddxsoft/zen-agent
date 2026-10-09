#[path = "support/v0220_native_tool.rs"]
mod fixture;

async fn registered_call(
    root: &std::path::Path,
    name: &str,
    input: serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    use zen_agent_ports::ToolRegistryPort;
    let registry =
        zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    let spec = registry.get_tool(name).await?.unwrap();
    let schema = spec.input_schema.raw_json_schema.unwrap();
    for key in schema["required"].as_array().unwrap() {
        assert!(input.get(key.as_str().unwrap()).is_some());
    }
    for key in input.as_object().unwrap().keys() {
        assert!(
            schema["properties"].get(key).is_some(),
            "undeclared {name}.{key}"
        );
    }
    fixture::call(root, name, input).await
}

#[tokio::test]
async fn v0220_registered_optional_arguments_control_real_execution() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    registered_call(root.path(),"native.fs.write",serde_json::json!({"path":"src/note.txt","content":"before\nNEEDLE\nafter","create_dirs":true})).await?;
    std::fs::write(root.path().join("outside.txt"), "needle")?;
    let glob = registered_call(
        root.path(),
        "native.fs.glob",
        serde_json::json!({"pattern":"**/*.txt","path":"src","limit":10}),
    )
    .await?;
    assert_eq!(
        glob["matches"],
        serde_json::json!([{"path":"src/note.txt","kind":"file"}])
    );
    let grep=registered_call(root.path(),"native.fs.grep",serde_json::json!({"query":"needle","path":"src","include":"**/*.txt","case_sensitive":false,"context_lines":1,"limit":10,"max_file_bytes":1024})).await?;
    assert_eq!(grep["returned_count"], 1);
    assert_eq!(grep["matches"][0]["before"], serde_json::json!(["before"]));
    assert_eq!(grep["matches"][0]["after"], serde_json::json!(["after"]));
    let edit=registered_call(root.path(),"native.fs.edit",serde_json::json!({"path":"src/note.txt","old_text":"NEEDLE","new_text":"changed","expected_hash":"stale","create_if_missing":false})).await?;
    assert_eq!(edit["status"], "failed");
    assert_eq!(edit["reason_code"], "coder.fs.edit.stale_content");
    let patch =
        "*** Begin Patch\n*** Update File: src/note.txt\n@@\n-NEEDLE\n+changed\n*** End Patch";
    let denied = registered_call(
        root.path(),
        "native.fs.patch",
        serde_json::json!({"patch":patch,"expected_files":["other.txt"],"apply_mode":"strict"}),
    )
    .await?;
    assert_eq!(denied["status"], "failed");
    assert_eq!(
        std::fs::read_to_string(root.path().join("src/note.txt"))?,
        "before\nNEEDLE\nafter"
    );
    let read = registered_call(
        root.path(),
        "native.fs.read",
        serde_json::json!({"path":"src/note.txt","offset_bytes":7,"max_bytes":4}),
    )
    .await?;
    assert_eq!(read["content"], "NEED");
    let list = registered_call(
        root.path(),
        "native.fs.list",
        serde_json::json!({"path":"src","max_depth":1,"limit":10}),
    )
    .await?;
    assert_eq!(list["returned_count"], 1);
    Ok(())
}

#[tokio::test]
async fn v0220_wrong_types_negative_values_and_invalid_enum_are_rejected() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("note.txt"), "needle")?;
    for (name, input) in [
        (
            "native.fs.read",
            serde_json::json!({"path":"note.txt","offset_bytes":-1}),
        ),
        (
            "native.fs.read",
            serde_json::json!({"path":"note.txt","max_bytes":"4"}),
        ),
        (
            "native.fs.grep",
            serde_json::json!({"query":"needle","limit":-1}),
        ),
        (
            "native.fs.write",
            serde_json::json!({"path":"note.txt","content":"new","create_dirs":"true"}),
        ),
        (
            "native.fs.patch",
            serde_json::json!({"patch":"","expected_files":[1]}),
        ),
    ] {
        assert!(fixture::call(root.path(), name, input).await.is_err());
    }
    let invalid = fixture::call(
        root.path(),
        "native.fs.patch",
        serde_json::json!({"patch":"","apply_mode":"fuzzy"}),
    )
    .await?;
    assert_eq!(invalid["status"], "failed");
    assert_eq!(
        std::fs::read_to_string(root.path().join("note.txt"))?,
        "needle"
    );
    Ok(())
}

#[tokio::test]
async fn v0220_registry_exposes_read_bounds_and_patch_array_items() -> anyhow::Result<()> {
    use zen_agent_ports::ToolRegistryPort;
    let registry =
        zen_agent_adapters::StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    let read = registry.get_tool("native.fs.read").await?.unwrap();
    let raw = read
        .input_schema
        .raw_json_schema
        .expect("native read raw schema");
    assert_eq!(raw["properties"]["max_bytes"]["minimum"], 4);
    assert_eq!(raw["properties"]["max_bytes"]["maximum"], 65536);
    assert_eq!(raw["properties"]["offset_bytes"]["minimum"], 0);
    let patch = registry
        .get_tool("native.fs.patch")
        .await?
        .unwrap()
        .input_schema
        .raw_json_schema
        .unwrap();
    assert_eq!(
        patch["properties"]["expected_files"]["items"]["type"],
        "string"
    );
    assert_eq!(
        patch["properties"]["apply_mode"]["enum"],
        serde_json::json!(["strict"])
    );
    Ok(())
}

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
