use std::time::Duration;

use zen_agent_domain::{
    FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind, SemanticFactClassification,
    SemanticFoldFallbackReason, SemanticFoldPolicy, SemanticFoldRuntimeInput,
    SemanticRouteAllowlistEntry, SourceSequenceRange,
};
use zen_agent_ports::{ModelAttemptContext, ModelRouteDescriptor};

fn route() -> ModelRouteDescriptor {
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

fn facts() -> Vec<FrontierFactSeed> {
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

fn runtime<'a>(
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

#[test]
fn extractor_classifies_sorts_and_bounds_selected_facts() {
    let mut seeds = facts();
    seeds.reverse();
    seeds.push(FrontierFactSeed {
        section: FrontierFactSection::RemainingWork,
        stable_key: "shareable.remaining.outside".into(),
        value: "outside".into(),
        source_range: SourceSequenceRange::new(9, 9).unwrap(),
        source_kind: FrontierFactSourceKind::AssistantMessage,
    });
    let input = zen_agent_app::extract_semantic_render_input_for_test(
        SourceSequenceRange::new(1, 2).unwrap(),
        &seeds,
        &SemanticFoldPolicy::v0192_canary(),
    )
    .unwrap();
    assert_eq!(input.goal.unwrap().stable_key, "shareable.goal.primary");
    assert_eq!(input.decisions.len(), 1);
    assert!(input.remaining_work.is_empty());
    assert_eq!(
        zen_agent_app::classify_semantic_seed_for_test(&seeds[0]),
        SemanticFactClassification::Shareable
    );
}

#[test]
fn any_unsafe_selected_seed_denies_the_complete_input() {
    let mut seeds = facts();
    seeds.push(FrontierFactSeed {
        section: FrontierFactSection::MaterialToolOutcomes,
        stable_key: "shareable.outcomes.raw".into(),
        value: "{\"authorization\":\"Bearer poison\"}".into(),
        source_range: SourceSequenceRange::new(2, 2).unwrap(),
        source_kind: FrontierFactSourceKind::RawToolPayload,
    });
    assert_eq!(
        zen_agent_app::extract_semantic_render_input_for_test(
            SourceSequenceRange::new(1, 2).unwrap(),
            &seeds,
            &SemanticFoldPolicy::v0192_canary(),
        ),
        Err(SemanticFoldFallbackReason::ClassificationDenied)
    );
}

#[test]
fn canonical_typed_runtime_projection_is_shareable_but_untrusted_json_is_not() {
    let mut trusted = facts()[0].clone();
    trusted.value = r#"{"to_state":"completed"}"#.into();
    trusted.source_kind = FrontierFactSourceKind::RuntimeEventProjection;
    assert_eq!(
        zen_agent_app::classify_semantic_seed_for_test(&trusted),
        SemanticFactClassification::Shareable
    );
    trusted.source_kind = FrontierFactSourceKind::AssistantMessage;
    assert_eq!(
        zen_agent_app::classify_semantic_seed_for_test(&trusted),
        SemanticFactClassification::Unknown
    );
}

#[test]
fn preflight_builds_two_message_tools_empty_guarded_request() {
    let workspaces = vec!["workspace-a".to_owned()];
    let routes = vec![SemanticRouteAllowlistEntry {
        route_id: "primary".into(),
        provider_id: "provider-a".into(),
        model_id: "model-a".into(),
        data_processing_policy_id: "policy-a".into(),
        data_processing_policy_revision: 1,
    }];
    let prepared = zen_agent_app::prepare_semantic_request_for_test(
        runtime(&workspaces, &routes),
        route(),
        SourceSequenceRange::new(1, 2).unwrap(),
        &facts(),
        &SemanticFoldPolicy::v0192_canary(),
    )
    .unwrap();
    assert_eq!(prepared.request.messages.len(), 2);
    assert!(prepared.request.tools.is_empty());
    assert!(prepared.estimated_input_units > 0);
    assert_eq!(prepared.route_identity.route_id, "primary");
    let system = &prepared.request.messages[0].content;
    assert!(system.contains("For every stable_key in the input"));
    assert!(system.contains("exact marker [fact:<stable_key>]"));
    assert!(system.contains("summary value MUST be one plain-text JSON string"));
    assert!(system.contains("Never put { or } inside summary"));
    assert!(system.contains(
        r#"Correct: {"schema_revision":1,"summary":"[fact:example.key] plain-text fact or reference"}. Wrong: {"schema_revision":1,"summary":{"example.key":"fact"}}."#
    ));
}

#[test]
fn preflight_and_dispatch_binding_fail_closed_before_call() {
    let workspaces = vec!["workspace-a".to_owned()];
    let routes = vec![SemanticRouteAllowlistEntry {
        route_id: "primary".into(),
        provider_id: "provider-a".into(),
        model_id: "model-a".into(),
        data_processing_policy_id: "policy-a".into(),
        data_processing_policy_revision: 1,
    }];
    let mut missing_max = route();
    missing_max.max_context_units = None;
    assert_eq!(
        zen_agent_app::prepare_semantic_request_for_test(
            runtime(&workspaces, &routes),
            missing_max,
            SourceSequenceRange::new(1, 2).unwrap(),
            &facts(),
            &SemanticFoldPolicy::v0192_canary(),
        )
        .unwrap_err(),
        SemanticFoldFallbackReason::FinalGuardBlocked
    );

    let prepared = zen_agent_app::prepare_semantic_request_for_test(
        runtime(&workspaces, &routes),
        route(),
        SourceSequenceRange::new(1, 2).unwrap(),
        &facts(),
        &SemanticFoldPolicy::v0192_canary(),
    )
    .unwrap();
    let mut drifted = route();
    drifted.model = "model-b".into();
    let drifted_attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, None, &drifted);
    assert_eq!(
        zen_agent_app::validate_semantic_dispatch_binding_for_test(
            &prepared,
            &drifted,
            &drifted_attempt
        ),
        Err(SemanticFoldFallbackReason::RouteDrift)
    );
    let fallback_attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, Some(0), &route());
    assert_eq!(
        zen_agent_app::validate_semantic_dispatch_binding_for_test(
            &prepared,
            &route(),
            &fallback_attempt
        ),
        Err(SemanticFoldFallbackReason::RouteDrift)
    );

    let mut tools_tampered = prepared.clone();
    tools_tampered
        .request
        .tools
        .push(zen_agent_domain::ToolSpec::native(
            "forbidden",
            "must remain empty",
            zen_agent_domain::ToolInputSchema::object(vec![]),
        ));
    let primary_attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, None, &route());
    assert_eq!(
        zen_agent_app::validate_semantic_dispatch_binding_for_test(
            &tools_tampered,
            &route(),
            &primary_attempt,
        ),
        Err(SemanticFoldFallbackReason::RouteDrift)
    );
}

#[test]
fn runtime_mismatch_and_route_budget_deny_preflight() {
    let workspaces = vec!["workspace-a".to_owned()];
    let routes = vec![SemanticRouteAllowlistEntry {
        route_id: "primary".into(),
        provider_id: "provider-a".into(),
        model_id: "model-a".into(),
        data_processing_policy_id: "policy-a".into(),
        data_processing_policy_revision: 1,
    }];
    let mut wrong_workspace = runtime(&workspaces, &routes);
    wrong_workspace.workspace_id = "workspace-b";
    assert_eq!(
        zen_agent_app::prepare_semantic_request_for_test(
            wrong_workspace,
            route(),
            SourceSequenceRange::new(1, 2).unwrap(),
            &facts(),
            &SemanticFoldPolicy::v0192_canary(),
        )
        .unwrap_err(),
        SemanticFoldFallbackReason::WorkspaceNotAllowlisted
    );
    let mut wrong_policy = runtime(&workspaces, &routes);
    wrong_policy.policy_id = Some("policy-b");
    assert_eq!(
        zen_agent_app::prepare_semantic_request_for_test(
            wrong_policy,
            route(),
            SourceSequenceRange::new(1, 2).unwrap(),
            &facts(),
            &SemanticFoldPolicy::v0192_canary(),
        )
        .unwrap_err(),
        SemanticFoldFallbackReason::PolicyMismatch
    );
    let mut tiny = route();
    tiny.max_context_units = Some(640);
    assert_eq!(
        zen_agent_app::prepare_semantic_request_for_test(
            runtime(&workspaces, &routes),
            tiny,
            SourceSequenceRange::new(1, 2).unwrap(),
            &facts(),
            &SemanticFoldPolicy::v0192_canary(),
        )
        .unwrap_err(),
        SemanticFoldFallbackReason::FinalGuardBlocked
    );
}

#[test]
fn duplicate_resolution_and_utf8_truncation_are_deterministic() {
    let mut seeds = facts();
    seeds.push(FrontierFactSeed {
        section: FrontierFactSection::Decisions,
        stable_key: "shareable.decisions.route".into(),
        value: "较新的决定".repeat(100),
        source_range: SourceSequenceRange::new(2, 2).unwrap(),
        source_kind: FrontierFactSourceKind::AssistantMessage,
    });
    let input = zen_agent_app::extract_semantic_render_input_for_test(
        SourceSequenceRange::new(1, 2).unwrap(),
        &seeds,
        &SemanticFoldPolicy::v0192_canary(),
    )
    .unwrap();
    assert_eq!(input.decisions.len(), 1);
    assert!(input.decisions[0].value.len() <= 256);
    assert!(std::str::from_utf8(input.decisions[0].value.as_bytes()).is_ok());
}
