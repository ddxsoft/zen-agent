use anyhow::Result;
use zen_agent_adapters::{native_tool_input_schema, StaticNativeToolRegistry};
use zen_agent_domain::*;
use zen_agent_llm_bridge::project::{chat_request_to_llm_request, RequestProjectionContext};
use zen_agent_ports::ToolRegistryPort;
const NAMES: [&str; 4] = [
    "native.web.search",
    "native.web.fetch",
    "knowledge.search",
    "knowledge.fetch",
];

#[tokio::test]
async fn history_canonical_names_and_strict_schemas_survive_actual_model_projection() -> Result<()>
{
    let registry = StaticNativeToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    let names = [
        "native.history.search".to_owned(),
        "native.history.read".to_owned(),
    ];
    let mapping =
        ToolNameProjectionSnapshot::build(EffectiveToolNamePolicy::ProviderSafeV1, &names)?;
    for name in &names {
        let mut spec = registry
            .get_tool(name)
            .await?
            .expect("registered history tool");
        assert_eq!(spec.availability, ToolAvailability::Disabled);
        spec.availability = ToolAvailability::Available;
        let expected = history_input_schema(name)?;
        assert_eq!(native_tool_input_schema(name)?, expected);
        assert_eq!(spec.input_schema, expected);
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
            expected.raw_json_schema.unwrap()
        );
        let wire = mapping.wire_for_canonical(name).unwrap();
        assert!(!wire.contains('.'));
        assert_eq!(
            mapping.resolve_returned_name(wire).canonical_or_raw_name,
            *name
        );
    }
    assert!(mapping.wire_for_canonical("history.search").is_none());
    Ok(())
}
#[tokio::test]
async fn retrieval_registry_metadata_defaults_closed_and_readiness_is_independent() -> Result<()> {
    let default = StaticNativeToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    for name in NAMES {
        let s = default
            .get_tool(name)
            .await?
            .expect("registered retrieval spec");
        assert_eq!(s.availability, ToolAvailability::SetupNeeded);
        assert_eq!(s.backend, ToolBackend::NativeBuiltin);
        assert_eq!(s.source, ToolSource::StaticBuiltin);
        assert_eq!(s.scope, ToolScope::ModelVisible);
        assert_eq!(s.category, ToolCategory::Integration);
        assert_eq!(s.permission_level, ToolPermissionLevel::Read);
        assert_eq!(s.max_result_bytes, Some(65536));
        assert_eq!(s.default_compaction_rule, "retrieval_bounded_passthrough");
        let web = name.starts_with("native.web.");
        assert_eq!(s.requires_approval_hint, web);
        assert_eq!(s.toolset, if web { "web" } else { "knowledge" });
        assert_eq!(
            s.required_sandbox_capabilities,
            vec![if web { "network" } else { "filesystem_read" }]
        );
    }
    for (web, knowledge) in [
        (ToolAvailability::Available, ToolAvailability::SetupNeeded),
        (ToolAvailability::Disabled, ToolAvailability::Available),
    ] {
        let r = default
            .clone()
            .with_retrieval_availability(web.clone(), knowledge.clone());
        for name in NAMES {
            assert_eq!(
                r.get_tool(name).await?.unwrap().availability,
                if name.starts_with("native.web.") {
                    web.clone()
                } else {
                    knowledge.clone()
                }
            );
        }
    }
    Ok(())
}
#[tokio::test]
async fn all_retrieval_fields_survive_actual_llm_projection_and_match_domain_schema() -> Result<()>
{
    let r = StaticNativeToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git()
        .with_retrieval_availability(ToolAvailability::Available, ToolAvailability::Available);
    for name in NAMES {
        let s = r.get_tool(name).await?.expect("retrieval tool");
        let expected = retrieval_input_schema(name)?;
        assert_eq!(s.input_schema, expected);
        assert_eq!(native_tool_input_schema(name)?, expected);
        let projected = chat_request_to_llm_request(
            ChatCompletionRequest {
                messages: vec![],
                tools: vec![s],
            },
            RequestProjectionContext {
                request_id: None,
                provider_profile: None,
            },
        )?;
        let schema = &projected.tools[0].parameters.schema;
        assert_eq!(*schema, expected.raw_json_schema.unwrap());
        assert_eq!(schema["additionalProperties"], false);
        assert!(serde_json::to_vec(schema)?.len() <= 16384);
        let p = &schema["properties"];
        assert_eq!(p["max_output_bytes"]["minimum"], 4096);
        assert_eq!(p["max_output_bytes"]["maximum"], 65536);
        match name {
            "native.web.search" => {
                for k in ["include_domains", "exclude_domains"] {
                    assert_eq!(p[k]["items"]["type"], "string");
                    assert_eq!(p[k]["maxItems"], 20);
                }
                assert_eq!(
                    p["search_depth"]["enum"],
                    serde_json::json!(["basic", "advanced"])
                );
                assert_eq!(p["max_results"]["maximum"], 10);
                assert_eq!(p["query"]["maxLength"], 4096);
                assert_eq!(p["country"]["type"], "string");
                assert_eq!(p["chunks_per_source"]["minimum"], 1);
                assert_eq!(p["chunks_per_source"]["maximum"], 3);
                assert!(
                    p.get("start_date").is_some()
                        && p.get("end_date").is_some()
                        && p.get("time_range").is_some()
                );
            }
            "native.web.fetch" => {
                assert_eq!(p["urls"]["maxItems"], 10);
                assert_eq!(p["focus"]["required"], serde_json::json!(["query"]));
                assert_eq!(p["focus"]["properties"]["chunks_per_source"]["default"], 3);
                assert_eq!(p["urls"]["items"]["maxLength"], 2048);
                assert_eq!(p["cursor"]["maxLength"], 128);
                assert_eq!(p["format"]["enum"], serde_json::json!(["markdown", "text"]));
                assert!(schema.get("oneOf").is_none());
            }
            "knowledge.search" => {
                for k in ["backend_ids", "source_ids"] {
                    assert_eq!(p[k]["maxItems"], 32);
                    assert_eq!(p[k]["items"]["type"], "string");
                }
                assert_eq!(p["top_k"]["maximum"], 20);
                assert_eq!(p["token_budget"]["maximum"], 8192);
            }
            _ => {
                assert_eq!(p["max_bytes"]["minimum"], 4);
                assert_eq!(p["max_bytes"]["maximum"], 32768);
                assert_eq!(p["reference_id"]["maxLength"], 128);
            }
        }
        assert!(schema.to_string().contains("UTF-8"));
    }
    Ok(())
}
#[test]
fn original_name_mapping_roundtrips_all_four_canonical_names_without_aliases() -> Result<()> {
    let names = NAMES.map(String::from);
    let s = ToolNameProjectionSnapshot::build(EffectiveToolNamePolicy::ProviderSafeV1, &names)?;
    for name in NAMES {
        let wire = s.wire_for_canonical(name).unwrap();
        assert!(!wire.contains('.'));
        assert_eq!(s.resolve_returned_name(wire).canonical_or_raw_name, name);
    }
    assert!(s.wire_for_canonical("web.search").is_none());
    Ok(())
}
