use zen_agent_core::{SemanticFoldProfileConfig, SemanticFoldRouteProfileConfig};
use zen_agent_service::config::{resolve_semantic_fold_runtime_config, ResolvedChatModelConfig};

fn matching(enabled: bool, kill_switch: bool) -> SemanticFoldProfileConfig {
    SemanticFoldProfileConfig {
        enabled,
        kill_switch,
        workspace_allowlist: vec!["workspace-a".into()],
        routes: vec![SemanticFoldRouteProfileConfig {
            route_id: "primary".into(),
            provider: "stub".into(),
            model: "stub".into(),
            data_processing_policy_id: "shareable-v1".into(),
            data_processing_policy_revision: 1,
        }],
    }
}

#[test]
fn absent_is_disabled_and_exact_primary_canary_resolves() {
    let model = ResolvedChatModelConfig::stub_default();
    let absent = resolve_semantic_fold_runtime_config(None, &model).unwrap();
    assert!(!absent.enabled);
    assert!(absent.route_allowlist.is_empty());

    let canary =
        resolve_semantic_fold_runtime_config(Some(&matching(true, false)), &model).unwrap();
    assert!(canary.enabled);
    assert!(!canary.kill_switch);
    assert_eq!(canary.workspace_allowlist, ["workspace-a"]);
    assert_eq!(canary.route_allowlist[0].route_id, "primary");
}

#[test]
fn route_drift_and_fallback_only_routes_fail_startup_while_kill_switch_is_preserved() {
    let model = ResolvedChatModelConfig::stub_default();
    for mut profile in [matching(true, false), matching(true, false)] {
        if profile.routes[0].route_id == "primary" {
            profile.routes[0].route_id = "fallback-0".into();
        }
        assert!(resolve_semantic_fold_runtime_config(Some(&profile), &model).is_err());
    }
    let killed = resolve_semantic_fold_runtime_config(Some(&matching(true, true)), &model).unwrap();
    assert!(killed.enabled);
    assert!(killed.kill_switch);
}
