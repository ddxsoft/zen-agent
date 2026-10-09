#[path = "support/v0220_native_tool.rs"]
mod fixture;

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
