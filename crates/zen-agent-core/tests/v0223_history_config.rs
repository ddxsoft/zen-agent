use anyhow::Result;

#[test]
fn history_configuration_defaults_off_and_rejects_unknown_authority_fields() -> Result<()> {
    let settings: zen_agent_core::HistoryEvidenceConfig = serde_json::from_str("{}")?;
    assert!(!settings.enabled);
    assert_eq!(settings.reindex_nonce, 0);
    for field in ["owner", "workspace_id", "grant"] {
        assert!(
            serde_json::from_value::<zen_agent_core::HistoryEvidenceConfig>(
                serde_json::json!({(field):"forged"})
            )
            .is_err()
        );
    }
    Ok(())
}

#[test]
fn history_profile_roundtrips_explicit_opt_in_and_reindex_nonce() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
    value["history_evidence"] = serde_json::json!({"enabled":true,"reindex_nonce":7});
    std::fs::write(
        &layout.service_config_path,
        serde_json::to_vec_pretty(&value)?,
    )?;
    let profile = zen_agent_core::load_service_profile_config(&layout.service_config_path)?;
    let json = serde_json::to_value(profile)?;
    assert_eq!(json["history_evidence"]["enabled"], true);
    assert_eq!(json["history_evidence"]["reindex_nonce"], 7);
    Ok(())
}
