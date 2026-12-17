use anyhow::Result;
use serde_json::json;
use zen_agent_adapters::StaticNativeToolRegistry;
use zen_agent_ports::ToolRegistryPort;

#[tokio::test]
async fn memory_recall_publishes_bounded_runtime_input_contract() -> Result<()> {
    let tool = StaticNativeToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git()
        .get_tool("memory.recall_on_demand")
        .await?
        .expect("registered memory recall");
    let schema = tool
        .input_schema
        .raw_json_schema
        .expect("bounded raw schema");
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["required"], json!(["query_text", "scopes", "limit"]));
    let properties = &schema["properties"];
    assert_eq!(properties["query_text"]["type"], "string");
    assert_eq!(properties["query_text"]["minLength"], 1);
    assert_eq!(properties["query_text"]["maxLength"], 512);
    assert_eq!(properties["scopes"]["type"], "array");
    assert_eq!(properties["scopes"]["minItems"], 1);
    assert_eq!(properties["scopes"]["items"]["type"], "string");
    assert_eq!(
        properties["scopes"]["items"]["enum"],
        json!(["USER", "WORKSPACE", "SESSION"])
    );
    for (field, minimum, maximum) in [("limit", 1, 20), ("char_budget", 1, 8192)] {
        assert_eq!(properties[field]["type"], "integer");
        assert_eq!(properties[field]["minimum"], minimum);
        assert_eq!(properties[field]["maximum"], maximum);
    }
    assert_eq!(properties["min_score"]["type"], "integer");
    assert_eq!(properties["min_score"]["minimum"], 0);
    assert_eq!(properties["min_score"]["maximum"], u32::MAX);
    assert_eq!(properties["external_scope"]["type"], "string");
    assert_eq!(properties["external_scope"]["minLength"], 1);
    assert_eq!(properties["external_scope"]["maxLength"], 128);
    assert_eq!(
        properties["external_scope"]["pattern"],
        "^[a-z0-9][a-z0-9._:/-]{0,127}$"
    );
    Ok(())
}
