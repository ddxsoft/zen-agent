use zen_agent_adapters::{native_tool_input_schema, StaticToolRegistry};
use zen_agent_domain::ChatCompletionRequest;
use zen_agent_llm_bridge::project::{chat_request_to_llm_request, RequestProjectionContext};
use zen_agent_ports::ToolRegistryPort;

#[tokio::test]
async fn registered_native_schemas_survive_real_llm_request_projection() -> anyhow::Result<()> {
    let registry = StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    for name in [
        "native.fs.read",
        "native.fs.write",
        "native.fs.list",
        "native.fs.glob",
        "native.fs.grep",
        "native.fs.edit",
        "native.fs.patch",
        "native.git.status",
        "native.git.log",
        "native.git.diff",
        "native.git.show",
    ] {
        let spec = registry
            .get_tool(name)
            .await?
            .expect("registered native tool");
        let schema = native_tool_input_schema(name)?;
        assert_eq!(spec.input_schema, schema);
        let projected = chat_request_to_llm_request(
            ChatCompletionRequest {
                messages: vec![],
                tools: vec![spec],
            },
            RequestProjectionContext {
                request_id: None,
                provider_profile: None,
            },
        )?;
        assert_eq!(
            projected.tools[0].parameters.schema,
            schema.raw_json_schema.unwrap()
        );
        assert_eq!(
            projected.tools[0].parameters.schema["additionalProperties"],
            false
        );
        let properties = &projected.tools[0].parameters.schema["properties"];
        if name == "native.fs.read" {
            assert_eq!(properties["max_bytes"]["maximum"], 65536);
            assert_eq!(properties["offset_bytes"]["minimum"], 0);
        }
        if name == "native.fs.grep" {
            assert_eq!(properties["max_file_bytes"]["maximum"], 262144);
            assert_eq!(
                projected.tools[0].parameters.schema["required"],
                serde_json::json!(["query"])
            );
        }
        if name == "native.fs.patch" {
            assert_eq!(properties["expected_files"]["items"]["type"], "string");
            assert_eq!(
                properties["apply_mode"]["enum"],
                serde_json::json!(["strict"])
            );
        }
        if name == "native.git.show" {
            assert_eq!(
                projected.tools[0].parameters.schema["required"],
                serde_json::json!(["ref_name"])
            );
            assert!(properties.get("ref").is_none());
            assert!(properties.get("ref_name").is_some());
        }
        if name.starts_with("native.git.") {
            assert_eq!(properties["max_output_bytes"]["maximum"], 65536);
        }
    }
    assert!(native_tool_input_schema("unknown").is_err());
    Ok(())
}
