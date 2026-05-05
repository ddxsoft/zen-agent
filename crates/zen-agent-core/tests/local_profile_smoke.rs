use anyhow::Result;
use std::path::PathBuf;

#[test]
fn workspace_local_profile_freezes_expected_layout_contract() {
    let root = PathBuf::from("workspace-root");
    let layout = zen_agent_core::LocalProfileLayout::workspace_local(&root);

    assert_eq!(layout.profile_dir, root.join(".zen-agent"));
    assert_eq!(layout.state_db_path, root.join(".zen-agent").join("state.sqlite3"));
    assert_eq!(
        layout.service_config_path,
        root.join(".zen-agent").join("service.json")
    );
    assert_eq!(
        layout.client_config_path,
        root.join(".zen-agent").join("client.json")
    );
}

#[test]
fn initialize_profile_materializes_directories_and_default_config_files() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    assert!(layout.profile_dir.exists());
    assert!(layout.service_config_path.exists());
    assert!(layout.client_config_path.exists());
    assert!(layout.state_db_path.parent().expect("state dir").exists());
    Ok(())
}
