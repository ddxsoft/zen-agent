use zen_agent_core::{SemanticMemoryConfig, ServiceProfileConfig};

#[test]
fn local_profile_semantic_default_is_disabled_and_old_json_round_trips() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let old = std::fs::read_to_string(layout.service_config_path)?;
    let config: ServiceProfileConfig = serde_json::from_str(&old)?;
    assert!(config.semantic_memory.is_none());
    assert!(!SemanticMemoryConfig::default().enabled);
    assert!(!serde_json::to_value(config)?
        .as_object()
        .unwrap()
        .contains_key("semantic_memory"));
    Ok(())
}

#[test]
fn local_profile_semantic_rejects_remote_paths_and_unknown_credentials() {
    for invalid in [
        serde_json::json!({"enabled":true}),
        serde_json::json!({"enabled":true,"artifact_dir":"https://model","identity_manifest":"lock.json"}),
        serde_json::json!({"enabled":true,"artifact_dir":"\\\\server\\models","identity_manifest":"lock.json"}),
        serde_json::json!({"enabled":true,"artifact_dir":"models","identity_manifest":"file://server/lock"}),
        serde_json::json!({"enabled":true,"artifact_dir":"models","identity_manifest":"lock.json","api_key":"secret"}),
    ] {
        let parsed = serde_json::from_value::<SemanticMemoryConfig>(invalid);
        assert!(parsed.is_err(), "invalid semantic configuration accepted");
    }
    let valid: SemanticMemoryConfig = serde_json::from_value(
        serde_json::json!({"enabled":true,"artifact_dir":"models","identity_manifest":"lock.json"}),
    )
    .unwrap();
    valid.validate().unwrap();
    assert_eq!(valid.rebuild_nonce, 0);
}
