use zen_agent_adapters::bounded_sanitized_tool_output_projection;

const LIMIT: usize = 16 * 1024;

#[test]
fn filesystem_projection_reports_budget_or_redaction_failure_without_a_cursor() -> anyhow::Result<()>
{
    for (path, content, reason) in [
        ("p".repeat(1024), "normal", "fs.result_metadata_too_large"),
        (
            "p".into(),
            "token=synthetic-value",
            "fs.projection_redacted",
        ),
    ] {
        let raw=serde_json::json!({"path":path,"content":content,"bytes":content.len(),"truncated":false,"offset_bytes":0,"returned_bytes":content.len(),"next_offset_bytes":null,"file_version":"version"}).to_string();
        let output = bounded_sanitized_tool_output_projection(&raw, 128);
        assert!(output.len() <= 128);
        assert!(!output.contains("synthetic-value"));
        let value: serde_json::Value = serde_json::from_str(&output)?;
        assert_eq!(value["status"], "failed");
        assert_eq!(value["reason_code"], reason);
        assert!(value.get("next_offset_bytes").is_none());
    }
    Ok(())
}

#[test]
fn projection_is_non_empty_json_and_bounded() -> anyhow::Result<()> {
    let raw = serde_json::json!({ "stdout": "x".repeat(70_000) }).to_string();
    let projection = bounded_sanitized_tool_output_projection(&raw, LIMIT);
    let value: serde_json::Value = serde_json::from_str(&projection)?;

    assert!(!projection.is_empty());
    assert!(projection.len() <= LIMIT);
    assert_eq!(value["summary_kind"], "tool_event_output_projection");
    assert_eq!(value["original_bytes"], raw.len());
    assert_eq!(value["truncated"], true);
    Ok(())
}

#[test]
fn projection_is_utf8_nul_free_and_redacts_secret_like_tokens() -> anyhow::Result<()> {
    let raw = "输出\0 token=super-secret sk-live-secret 正常";
    let projection = bounded_sanitized_tool_output_projection(raw, LIMIT);
    let value: serde_json::Value = serde_json::from_str(&projection)?;
    let preview = value["selected_prefix"].as_str().unwrap_or_default();

    assert!(!projection.contains('\0'));
    assert!(!projection.contains("super-secret"));
    assert!(!projection.contains("sk-live-secret"));
    assert!(preview.contains("[REDACTED]"));
    assert_eq!(value["redaction_status"], "[REDACTED]");
    Ok(())
}

#[test]
fn projection_honors_utf8_byte_boundary() -> anyhow::Result<()> {
    let raw = serde_json::json!({ "text": "界".repeat(20_000) }).to_string();
    let projection = bounded_sanitized_tool_output_projection(&raw, LIMIT);

    assert!(projection.len() <= LIMIT);
    serde_json::from_str::<serde_json::Value>(&projection)?;
    Ok(())
}
