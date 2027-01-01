use taiyi_llm_catalog::{CapabilityRequirement, ModelCatalog, RouteSelectionRequest};
use taiyi_llm_reliable::LlmRoute;

#[test]
fn route_selection_accepts_host_owned_routes() {
    let catalog = ModelCatalog::default();
    let routes = vec![LlmRoute::new("route-1", "openai", "gpt-4o-mini")];
    let request = RouteSelectionRequest {
        routes,
        requirement: CapabilityRequirement {
            needs_tools: true,
            needs_streaming: false,
            needs_json_mode: false,
            estimated_context_tokens: None,
            required_input_modalities: vec![],
            required_output_modalities: vec![],
            needs_system_prompt: false,
            ..Default::default()
        },
        usage: None,
        order_by_estimated_cost: false,
    };

    let result =
        zen_agent_llm_bridge::catalog::select_catalog_routes_for_host(&catalog, request).unwrap();

    assert!(result.supported.is_empty());
    assert_eq!(result.rejected.len(), 1);
    assert_eq!(result.rejected[0].provider_id, "openai");
    assert_eq!(result.rejected[0].model, "gpt-4o-mini");
}
