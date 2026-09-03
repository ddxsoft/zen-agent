use zen_agent_core::{SemanticFoldProfileConfig, SemanticFoldRouteProfileConfig};

#[test]
fn absent_or_explicitly_disabled_semantic_profile_is_default_off() {
    let absent: zen_agent_core::ServiceProfileConfig = serde_json::from_str(
        r#"{"bind_address":"127.0.0.1:50051","chat_model":{"provider":"stub","base_url":null,"model":null,"api_key_env":null,"timeout_secs":null,"capabilities":null,"models":[]}}"#,
    )
    .unwrap();
    assert!(absent.semantic_fold.is_none());

    let disabled = SemanticFoldProfileConfig::default();
    assert!(!disabled.enabled);
    assert!(disabled.validate().is_ok());
}

#[test]
fn enabled_profile_requires_exact_unique_workspace_route_and_policy() {
    let valid = SemanticFoldProfileConfig {
        enabled: true,
        kill_switch: false,
        workspace_allowlist: vec!["workspace-a".into()],
        routes: vec![SemanticFoldRouteProfileConfig {
            route_id: "primary".into(),
            provider: "openai-compatible".into(),
            model: "model-a".into(),
            data_processing_policy_id: "shareable-v1".into(),
            data_processing_policy_revision: 1,
        }],
    };
    assert!(valid.validate().is_ok());

    for invalid in [
        SemanticFoldProfileConfig {
            workspace_allowlist: vec![],
            ..valid.clone()
        },
        SemanticFoldProfileConfig {
            workspace_allowlist: vec!["*".into()],
            ..valid.clone()
        },
        SemanticFoldProfileConfig {
            workspace_allowlist: vec![" workspace-a".into()],
            ..valid.clone()
        },
        SemanticFoldProfileConfig {
            workspace_allowlist: vec!["workspace-a".into(), "workspace-a".into()],
            ..valid.clone()
        },
        SemanticFoldProfileConfig {
            routes: vec![],
            ..valid.clone()
        },
        SemanticFoldProfileConfig {
            routes: vec![SemanticFoldRouteProfileConfig {
                provider: "openai-*".into(),
                ..valid.routes[0].clone()
            }],
            ..valid.clone()
        },
        SemanticFoldProfileConfig {
            routes: vec![SemanticFoldRouteProfileConfig {
                data_processing_policy_revision: 2,
                ..valid.routes[0].clone()
            }],
            ..valid.clone()
        },
        SemanticFoldProfileConfig {
            routes: vec![valid.routes[0].clone(), valid.routes[0].clone()],
            ..valid
        },
    ] {
        assert!(invalid.validate().is_err());
    }
}

#[test]
fn semantic_profile_rejects_release_default_and_numeric_overrides() {
    let base = r#"{"enabled":false,"kill_switch":false,"workspace_allowlist":[],"routes":[]"#;
    assert!(serde_json::from_str::<SemanticFoldProfileConfig>(&format!(
        "{base},\"release_default\":true}}"
    ))
    .is_err());
    assert!(serde_json::from_str::<SemanticFoldProfileConfig>(&format!(
        "{base},\"timeout_ms\":4000}}"
    ))
    .is_err());
}
