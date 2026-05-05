#[test]
fn tui_default_endpoint_targets_local_service_shell() {
    assert_eq!(
        zen_agent_tui::config::service_endpoint(None),
        "http://127.0.0.1:50051"
    );
}

#[test]
fn tui_endpoint_prefers_explicit_override() {
    assert_eq!(
        zen_agent_tui::config::service_endpoint(Some("http://127.0.0.1:62001".to_owned())),
        "http://127.0.0.1:62001"
    );
}

#[test]
fn tui_endpoint_falls_back_to_profile_file_before_default() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.client_config_path,
        r#"{"service_endpoint":"http://127.0.0.1:62111"}"#,
    )?;

    let endpoint =
        zen_agent_tui::config::service_endpoint_with_profile(None, Some(layout.profile_dir))?;
    assert_eq!(endpoint, "http://127.0.0.1:62111");
    Ok(())
}
