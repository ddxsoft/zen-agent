#[path = "support/v0220_native_tool.rs"]
mod fixture;

#[tokio::test]
async fn v0220_long_lines_match_before_utf8_display_truncation() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let line = format!("{}needle", "中".repeat(25_000));
    std::fs::write(
        root.path().join("long.txt"),
        format!("{line}\n{line}\n{line}"),
    )?;
    let result = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"needle","max_file_bytes":262144,"context_lines":3}),
    )
    .await?;
    assert_eq!(result["returned_count"], 3);
    for item in result["matches"].as_array().unwrap() {
        assert_eq!(item["line_truncated"], true);
        assert!(item["line"].as_str().unwrap().len() <= 2048);
    }
    assert!(result.to_string().len() <= 65536);
    Ok(())
}

#[tokio::test]
async fn v0220_compaction_keeps_incomplete_scan_reasons_and_io_stats() -> anyhow::Result<()> {
    use zen_agent_adapters::{
        bounded_sanitized_tool_output_projection, reduce_tool_output_projection,
    };
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("large.txt"), "x".repeat(65537))?;
    let result = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"absent"}),
    )
    .await?;
    let compacted = reduce_tool_output_projection(
        "native.fs.grep",
        &result.to_string(),
        &zen_agent_domain::ContextReductionPolicy::default(),
    )?
    .2;
    for text in [
        compacted,
        bounded_sanitized_tool_output_projection(&result.to_string(), 2048),
    ] {
        let value: serde_json::Value = serde_json::from_str(&text)?;
        for key in [
            "scan_complete",
            "partial_reason",
            "partial_reasons",
            "count_is_exact",
            "scanned_entries",
            "bytes_read",
            "skipped_large_file_count",
        ] {
            assert_eq!(value[key], result[key], "{key}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn v0220_real_compactor_accepts_small_scan_without_growing_its_evidence() -> anyhow::Result<()>
{
    use zen_agent_adapters::BuiltinToolOutputCompactor;
    use zen_agent_ports::{ToolOutputCompactionRequest, ToolOutputCompactorPort};
    let root = tempfile::tempdir()?;
    let output = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"absent"}),
    )
    .await?
    .to_string();
    let result = BuiltinToolOutputCompactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "default".into(),
            session_id: "session".into(),
            task_id: "task".into(),
            tool_call_id: "call".into(),
            tool_name: "native.fs.grep".into(),
            original_output_json: output.clone(),
            reduction_policy: Default::default(),
        })
        .await?;
    assert!(result.compacted_output_json.len() <= output.len());
    let value: serde_json::Value = serde_json::from_str(&result.compacted_output_json)?;
    assert_eq!(value["scan_complete"], true);
    assert_eq!(value["count_is_exact"], true);
    Ok(())
}

#[tokio::test]
async fn v0220_zero_match_scan_stops_at_the_directory_budget() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    for index in 0..4_100 {
        std::fs::write(root.path().join(format!("{index:05}.txt")), "normal")?;
    }
    let result = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"absent"}),
    )
    .await?;
    assert!(result["searched_file_count"].as_u64().unwrap() <= 4_096);
    assert_eq!(result["scan_complete"], false);
    assert_eq!(result["partial_reason"], "directory_budget");
    assert!(result["scanned_entries"].as_u64().unwrap() <= 4_096);
    assert!(result["matches"].as_array().unwrap().is_empty());
    Ok(())
}

#[tokio::test]
async fn v0220_large_file_and_result_limit_do_not_claim_complete_search() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("a.txt"), "needle\nneedle\nneedle")?;
    std::fs::write(root.path().join("large.txt"), "x".repeat(65_537))?;
    let limited = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"needle","limit":1}),
    )
    .await?;
    assert_eq!(limited["scan_complete"], false);
    assert_eq!(limited["count_is_exact"], false);
    let empty = fixture::call(
        root.path(),
        "native.fs.grep",
        serde_json::json!({"query":"absent"}),
    )
    .await?;
    assert_eq!(empty["scan_complete"], false);
    assert_eq!(empty["skipped_large_file_count"], 1);
    Ok(())
}
