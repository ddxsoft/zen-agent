use taiyi_llm_catalog::{CapabilityRequirement, ModelCatalog};

#[test]
fn catalog_public_api_is_available_to_bridge() {
    let catalog = ModelCatalog::default();
    let requirement = CapabilityRequirement {
        needs_tools: true,
        needs_streaming: false,
        needs_json_mode: false,
        estimated_context_tokens: None,
        required_input_modalities: vec![],
        required_output_modalities: vec![],
        needs_system_prompt: false,
        ..Default::default()
    };

    assert!(catalog.providers.is_empty());
    assert!(requirement.needs_tools);
}
