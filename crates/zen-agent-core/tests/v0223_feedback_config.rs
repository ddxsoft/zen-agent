use anyhow::Result;

#[test]
fn feedback_is_opt_in_for_legacy_and_empty_configs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let old = zen_agent_core::load_service_profile_config(&layout.service_config_path)?;
    assert!(!old.unwrap().knowledge_feedback.unwrap_or_default().enabled);
    let empty: zen_agent_core::KnowledgeFeedbackConfig = serde_json::from_str("{}")?;
    assert!(!empty.enabled);
    assert_eq!(empty.retention_days, 30);
    assert_eq!(
        serde_json::from_value::<zen_agent_core::KnowledgeFeedbackConfig>(serde_json::to_value(
            &empty
        )?)?,
        empty
    );
    Ok(())
}

#[test]
fn feedback_profile_preserves_opt_in_and_rejects_invalid_retention() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
    value["knowledge_feedback"] = serde_json::json!({"enabled":true,"retention_days":7});
    std::fs::write(&layout.service_config_path, serde_json::to_vec(&value)?)?;
    let profile = zen_agent_core::load_service_profile_config(&layout.service_config_path)?;
    assert_eq!(
        serde_json::to_value(profile)?["knowledge_feedback"]["enabled"],
        true
    );
    for days in [0, 31, 256] {
        value["knowledge_feedback"] = serde_json::json!({"enabled":true,"retention_days":days});
        std::fs::write(&layout.service_config_path, serde_json::to_vec(&value)?)?;
        assert!(zen_agent_core::load_service_profile_config(&layout.service_config_path).is_err());
    }
    value["knowledge_feedback"] = serde_json::json!({"enabled":true,"origin":"UserFeedback"});
    std::fs::write(&layout.service_config_path, serde_json::to_vec(&value)?)?;
    assert!(zen_agent_core::load_service_profile_config(&layout.service_config_path).is_err());
    Ok(())
}
