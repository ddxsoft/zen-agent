use zen_agent_domain::{
    resolve_semantic_fold_runtime, SanitizedFactSeed, SemanticCostState, SemanticDataClass,
    SemanticFactClassification, SemanticFoldAttemptState, SemanticFoldFallbackReason,
    SemanticFoldPolicy, SemanticFoldRuntimeInput, SemanticFoldRuntimeMode, SemanticPolicyDecision,
    SemanticRenderInput, SemanticRenderOutput, SemanticRouteAllowlistEntry, SourceSequenceRange,
    SEMANTIC_RENDER_SCHEMA_REVISION,
};

fn input() -> SemanticRenderInput {
    SemanticRenderInput {
        schema_revision: 1,
        source_range: SourceSequenceRange::new(2, 4).unwrap(),
        goal: Some(SanitizedFactSeed {
            stable_key: "shareable.goal.primary".into(),
            value: "Deliver M5".into(),
        }),
        constraints: vec![],
        decisions: vec![],
        completed_work: vec![],
        remaining_work: vec![],
        material_outcomes: vec![],
        errors_and_risks: vec![],
        durable_references: vec![],
    }
}

#[test]
fn frozen_policy_and_narrow_shapes_validate() {
    let policy = SemanticFoldPolicy::v0192_canary();
    assert_eq!(SEMANTIC_RENDER_SCHEMA_REVISION, 1);
    assert_eq!(policy.outbound_input_max_bytes, 8192);
    assert_eq!(policy.semantic_response_reserve_units, 640);
    assert_eq!(policy.max_attempts_per_invocation_candidate, 1);
    input().validate().unwrap();
    SemanticRenderOutput {
        schema_revision: 1,
        summary: "[fact:shareable.goal.primary] Deliver M5".into(),
    }
    .validate_shape()
    .unwrap();
    assert!(SemanticRenderOutput {
        schema_revision: 1,
        summary: " ".into()
    }
    .validate_shape()
    .is_err());
}

#[test]
fn input_rejects_duplicate_unsorted_and_oversize_facts() {
    let mut duplicate = input();
    duplicate.constraints = vec![
        SanitizedFactSeed {
            stable_key: "shareable.x".into(),
            value: "a".into(),
        },
        SanitizedFactSeed {
            stable_key: "shareable.x".into(),
            value: "b".into(),
        },
    ];
    assert!(duplicate.validate().is_err());

    let mut unsorted = input();
    unsorted.decisions = vec![
        SanitizedFactSeed {
            stable_key: "shareable.z".into(),
            value: "z".into(),
        },
        SanitizedFactSeed {
            stable_key: "shareable.a".into(),
            value: "a".into(),
        },
    ];
    assert!(unsorted.validate().is_err());

    let mut oversize = input();
    oversize.goal.as_mut().unwrap().value = "x".repeat(257);
    assert!(oversize.validate().is_err());
}

#[test]
fn runtime_resolution_is_exact_primary_only_and_kill_switch_wins() {
    let workspaces = vec!["workspace-a".to_owned()];
    let routes = vec![SemanticRouteAllowlistEntry {
        route_id: "primary".into(),
        provider_id: "provider-a".into(),
        model_id: "model-a".into(),
        data_processing_policy_id: "policy-a".into(),
        data_processing_policy_revision: 1,
    }];
    let enabled = resolve_semantic_fold_runtime(SemanticFoldRuntimeInput {
        globally_enabled: true,
        kill_switch: false,
        workspace_id: "workspace-a",
        workspace_allowlist: &workspaces,
        route_id: "primary",
        provider_id: "provider-a",
        model_id: "model-a",
        route_allowlist: &routes,
        policy_id: Some("policy-a"),
        policy_revision: Some(1),
        fallback_route_index: None,
    });
    assert_eq!(enabled.effective_mode, SemanticFoldRuntimeMode::Canary);
    assert!(enabled.semantic_final_guard_required && enabled.main_final_guard_required);

    let killed = resolve_semantic_fold_runtime(SemanticFoldRuntimeInput {
        kill_switch: true,
        ..SemanticFoldRuntimeInput {
            globally_enabled: true,
            kill_switch: false,
            workspace_id: "workspace-a",
            workspace_allowlist: &workspaces,
            route_id: "primary",
            provider_id: "provider-a",
            model_id: "model-a",
            route_allowlist: &routes,
            policy_id: Some("policy-a"),
            policy_revision: Some(1),
            fallback_route_index: None,
        }
    });
    assert_eq!(killed.effective_mode, SemanticFoldRuntimeMode::Disabled);
    assert_eq!(
        killed.fallback_reason,
        Some(SemanticFoldFallbackReason::Disabled)
    );

    let fallback = resolve_semantic_fold_runtime(SemanticFoldRuntimeInput {
        fallback_route_index: Some(0),
        ..SemanticFoldRuntimeInput {
            globally_enabled: true,
            kill_switch: false,
            workspace_id: "workspace-a",
            workspace_allowlist: &workspaces,
            route_id: "primary",
            provider_id: "provider-a",
            model_id: "model-a",
            route_allowlist: &routes,
            policy_id: Some("policy-a"),
            policy_revision: Some(1),
            fallback_route_index: None,
        }
    });
    assert_eq!(
        fallback.fallback_reason,
        Some(SemanticFoldFallbackReason::RouteNotAllowlisted)
    );

    let wrong_policy = resolve_semantic_fold_runtime(SemanticFoldRuntimeInput {
        policy_id: Some("policy-b"),
        ..SemanticFoldRuntimeInput {
            globally_enabled: true,
            kill_switch: false,
            workspace_id: "workspace-a",
            workspace_allowlist: &workspaces,
            route_id: "primary",
            provider_id: "provider-a",
            model_id: "model-a",
            route_allowlist: &routes,
            policy_id: Some("policy-a"),
            policy_revision: Some(1),
            fallback_route_index: None,
        }
    });
    assert_eq!(
        wrong_policy.fallback_reason,
        Some(SemanticFoldFallbackReason::PolicyMismatch)
    );
}

#[test]
fn outbound_evidence_is_derived_and_digest_only() {
    let evidence = zen_agent_domain::SemanticOutboundEvidence::from_preflight(
        &input(),
        &[SemanticDataClass::ShareableFact],
        SemanticPolicyDecision::Allow,
        1,
    )
    .unwrap();
    evidence.validate().unwrap();
    let encoded = serde_json::to_string(&evidence).unwrap();
    assert!(encoded.contains("content_digest_sha256"));
    for forbidden in [
        "Deliver M5",
        "prompt",
        "summary",
        "payload",
        "credential",
        "response",
    ] {
        assert!(!encoded.contains(forbidden));
    }
    assert!(zen_agent_domain::SemanticOutboundEvidence::from_preflight(
        &input(),
        &[SemanticDataClass::DurableReference],
        SemanticPolicyDecision::Allow,
        1,
    )
    .is_err());
}

#[test]
fn every_enum_round_trips_canonical_names() {
    for value in SemanticFactClassification::ALL {
        assert_eq!(
            SemanticFactClassification::parse_canonical(value.as_str()),
            Some(value)
        );
    }
    for value in SemanticDataClass::ALL {
        assert_eq!(
            SemanticDataClass::parse_canonical(value.as_str()),
            Some(value)
        );
    }
    for value in SemanticPolicyDecision::ALL {
        assert_eq!(
            SemanticPolicyDecision::parse_canonical(value.as_str()),
            Some(value)
        );
    }
    for value in SemanticCostState::ALL {
        assert_eq!(
            SemanticCostState::parse_canonical(value.as_str()),
            Some(value)
        );
    }
    for value in SemanticFoldRuntimeMode::ALL {
        assert_eq!(
            SemanticFoldRuntimeMode::parse_canonical(value.as_str()),
            Some(value)
        );
    }
    for value in SemanticFoldAttemptState::ALL {
        assert_eq!(
            SemanticFoldAttemptState::parse_canonical(value.as_str()),
            Some(value)
        );
    }
    for value in SemanticFoldFallbackReason::ALL {
        assert_eq!(
            SemanticFoldFallbackReason::parse_canonical(value.as_str()),
            Some(value)
        );
    }
}

#[test]
fn output_rejects_unknown_fields_and_outbound_type_has_no_content_authority() {
    assert!(serde_json::from_str::<SemanticRenderOutput>(
        r#"{"schema_revision":1,"summary":"safe","range":{"start":1,"end":2}}"#,
    )
    .is_err());
    let source = include_str!("../src/semantic_fold.rs");
    let body = source
        .split("pub struct SemanticOutboundEvidence")
        .nth(1)
        .unwrap()
        .split("impl SemanticOutboundEvidence")
        .next()
        .unwrap();
    for forbidden in [
        "content:",
        "prompt:",
        "summary:",
        "payload:",
        "credential:",
        "response:",
    ] {
        assert!(
            !body.contains(forbidden),
            "forbidden evidence field {forbidden}"
        );
    }
}
