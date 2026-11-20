use std::time::Duration;
use zen_agent_domain::{
    FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind, SemanticFoldRuntimeInput,
    SemanticRouteAllowlistEntry, SourceSequenceRange,
};
use zen_agent_ports::ModelRouteDescriptor;

pub(super) fn route() -> ModelRouteDescriptor {
    ModelRouteDescriptor {
        route_id: "primary".into(),
        provider: "provider-a".into(),
        model: "model-a".into(),
        supports_tools: true,
        supports_streaming: true,
        max_context_units: Some(4096),
        request_timeout: Duration::from_secs(3),
        stream_idle_timeout: Duration::from_secs(3),
    }
}

pub(super) fn facts() -> Vec<FrontierFactSeed> {
    vec![
        FrontierFactSeed {
            section: FrontierFactSection::Goal,
            stable_key: "shareable.goal.primary".into(),
            value: "Deliver M5 safely".into(),
            source_range: SourceSequenceRange::new(1, 1).unwrap(),
            source_kind: FrontierFactSourceKind::AssistantMessage,
        },
        FrontierFactSeed {
            section: FrontierFactSection::Decisions,
            stable_key: "shareable.decisions.route".into(),
            value: "Use the exact primary route".into(),
            source_range: SourceSequenceRange::new(2, 2).unwrap(),
            source_kind: FrontierFactSourceKind::AssistantMessage,
        },
    ]
}

pub(super) fn runtime<'a>(
    workspaces: &'a [String],
    routes: &'a [SemanticRouteAllowlistEntry],
) -> SemanticFoldRuntimeInput<'a> {
    SemanticFoldRuntimeInput {
        globally_enabled: true,
        kill_switch: false,
        workspace_id: "workspace-a",
        workspace_allowlist: workspaces,
        route_id: "primary",
        provider_id: "provider-a",
        model_id: "model-a",
        route_allowlist: routes,
        policy_id: Some("policy-a"),
        policy_revision: Some(1),
        fallback_route_index: None,
    }
}
