use taiyi_llm_core::{LlmContentBlock, LlmMessage};
use zen_agent_domain::{
    ChatCompletionRequest, ModelMessage, ModelToolCall, ToolInputSchema, ToolSpec,
};
use zen_agent_llm_bridge::project::{chat_request_to_llm_request, RequestProjectionContext};

#[test]
fn preserves_remote_schema_and_native_optional_fields() {
    let schema = serde_json::json!({"type":"object","properties":{"count":{"type":"integer"},"options":{"type":"object","properties":{"tags":{"type":"array","items":{"enum":["a","b"]}}}}},"required":["count"]});
    let remote = ToolInputSchema::from_json_schema(schema.clone()).unwrap();
    let native = ToolInputSchema::object_with_optional(
        vec![("path".into(), "string".into())],
        vec![("limit".into(), "integer".into())],
    );
    let legacy: ToolInputSchema =
        serde_json::from_str(r#"{"required_fields":[],"optional_fields":[]}"#).unwrap();
    assert!(legacy.raw_json_schema.is_none());
    let projected = chat_request_to_llm_request(
        ChatCompletionRequest {
            messages: vec![],
            tools: vec![
                ToolSpec::native("remote", "remote", remote),
                ToolSpec::native("native", "native", native),
            ],
        },
        RequestProjectionContext {
            request_id: None,
            provider_profile: None,
        },
    )
    .unwrap();
    assert_eq!(projected.tools[0].parameters.schema, schema);
    assert_eq!(
        projected.tools[1].parameters.schema["properties"]["limit"]["type"],
        "integer"
    );
    assert_eq!(
        projected.tools[1].parameters.schema["required"],
        serde_json::json!(["path"])
    );
}

#[test]
fn projects_chat_request_messages_tools_and_metadata() {
    let request = ChatCompletionRequest {
        messages: vec![
            ModelMessage::system("You are concise."),
            ModelMessage::user("Find file"),
            ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                tool_call_id: "call_1".to_owned(),
                tool_name: "read_file".to_owned(),
                arguments_json: r#"{"path":"Cargo.toml"}"#.to_owned(),
            }]),
            ModelMessage::tool("call_1", Some("read_file".to_owned()), "workspace cargo"),
        ],
        tools: vec![ToolSpec::native(
            "read_file",
            "Read a workspace file",
            ToolInputSchema::object(vec![("path".to_owned(), "string".to_owned())]),
        )],
    };

    let projected = chat_request_to_llm_request(
        request,
        RequestProjectionContext {
            request_id: Some("req_1".to_owned()),
            provider_profile: Some("local-openai".to_owned()),
        },
    )
    .expect("request projection should succeed");

    assert_eq!(
        projected.system,
        Some(vec![LlmContentBlock::Text("You are concise.".to_owned())])
    );
    assert_eq!(
        projected.messages[0],
        LlmMessage::User {
            content: vec![LlmContentBlock::Text("Find file".to_owned())]
        }
    );
    assert_eq!(
        projected.messages[1],
        LlmMessage::Assistant {
            content: None,
            tool_calls: vec![taiyi_llm_core::LlmToolCall {
                id: "call_1".to_owned(),
                name: "read_file".to_owned(),
                arguments_json: serde_json::json!({"path": "Cargo.toml"}),
            }],
        }
    );
    assert_eq!(
        projected.messages[2],
        LlmMessage::Tool {
            tool_call_id: "call_1".to_owned(),
            content: vec![LlmContentBlock::Text("workspace cargo".to_owned())],
        }
    );
    assert_eq!(projected.tools[0].name, "read_file");
    assert_eq!(
        projected.tools[0].parameters.schema,
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    );
    assert_eq!(projected.metadata.request_id.as_deref(), Some("req_1"));
    assert_eq!(
        projected.metadata.tags.get("host").map(String::as_str),
        Some("zen-agent")
    );
    assert_eq!(
        projected
            .metadata
            .tags
            .get("provider_profile")
            .map(String::as_str),
        Some("local-openai")
    );
    assert_eq!(projected.response_format, None);
}

#[test]
fn projects_assistant_tool_calls_with_reasoning_content_as_thinking_block() {
    let request = ChatCompletionRequest {
        messages: vec![ModelMessage::assistant_tool_calls_with_reasoning(
            vec![ModelToolCall {
                tool_call_id: "call_1".to_owned(),
                tool_name: "native_web_search".to_owned(),
                arguments_json: r#"{"query":"tavily"}"#.to_owned(),
            }],
            Some("Need to search official docs.".to_owned()),
        )],
        tools: vec![],
    };

    let projected = chat_request_to_llm_request(
        request,
        RequestProjectionContext {
            request_id: None,
            provider_profile: None,
        },
    )
    .expect("request projection should succeed");

    assert_eq!(
        projected.messages[0],
        LlmMessage::Assistant {
            content: Some(vec![LlmContentBlock::Thinking(
                "Need to search official docs.".to_owned()
            )]),
            tool_calls: vec![taiyi_llm_core::LlmToolCall {
                id: "call_1".to_owned(),
                name: "native_web_search".to_owned(),
                arguments_json: serde_json::json!({"query": "tavily"}),
            }],
        }
    );
}
