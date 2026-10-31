use anyhow::Result;
use zen_agent_adapters::native_tool_input_schema;

#[test]
fn feedback_schemas_offer_no_origin_workspace_or_free_text_authority() -> Result<()> {
    for name in ["knowledge.feedback", "knowledge.usage_report"] {
        let schema = native_tool_input_schema(name)?;
        let value = serde_json::to_value(schema)?;
        let text = value.to_string();
        assert!(text.contains("additionalProperties"));
        for forbidden in ["\"origin\"", "\"workspace_id\"", "\"note\"", "\"eval\""] {
            assert!(!text.contains(forbidden));
        }
    }
    Ok(())
}

#[tokio::test]
async fn feedback_write_and_report_read_use_original_governance_and_bounded_compaction(
) -> Result<()> {
    use zen_agent_domain::*;
    use zen_agent_ports::ToolRegistryPort;
    let registry =
        zen_agent_adapters::StaticNativeToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    for (name, permission, bound) in [
        ("knowledge.feedback", ToolPermissionLevel::Write, 4096),
        ("knowledge.usage_report", ToolPermissionLevel::Read, 16384),
    ] {
        let spec = registry.get_tool(name).await?.unwrap();
        assert_eq!(spec.availability, ToolAvailability::Disabled);
        assert_eq!(spec.permission_level, permission);
        assert_eq!(spec.max_result_bytes, Some(bound));
        let output = serde_json::json!({"sample_count":1,"dropped_count":0}).to_string();
        let projected = zen_agent_adapters::reduce_tool_output_projection(
            name,
            &output,
            &ContextReductionPolicy::default(),
        )?;
        assert_eq!(projected.2, output);
        let too_large = serde_json::json!({"data":"x".repeat(bound)}).to_string();
        assert!(zen_agent_adapters::reduce_tool_output_projection(
            name,
            &too_large,
            &ContextReductionPolicy::default()
        )
        .is_err());
    }
    Ok(())
}
