use std::path::Path;

#[test]
fn every_retired_legacy_behavior_has_a_canonical_test_target() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let required = [
        ("composer_interaction_smoke.rs", "composer"),
        ("approval_input_capture_smoke.rs", "Approval"),
        ("preview_bootstrap_smoke.rs", "configured_skills"),
        ("grpc_chat_runtime_smoke.rs", "TypedClientEffectHandler"),
        ("operator_views_snapshot.rs", "WorkView"),
        ("operator_effects_grpc_smoke.rs", "Effect"),
        ("diagnostics_provider_error_safety.rs", "provider"),
        ("semantic_projection_smoke.rs", "Presentation"),
        ("tool_result_projection_smoke.rs", "Tool"),
        ("terminal_guard_smoke.rs", "restore"),
    ];

    for (file, anchor) in required {
        let body = std::fs::read_to_string(root.join("tests").join(file)).expect(file);
        assert!(body.contains(anchor), "{file} lacks {anchor}");
    }
}
