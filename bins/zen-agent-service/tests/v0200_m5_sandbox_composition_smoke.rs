use anyhow::Result;
use std::{fs, path::PathBuf};
use zen_agent_app::{RuntimeBuilder, SandboxRuntimeBootstrapConfig};

#[test]
fn runtime_builder_accepts_only_data_only_sandbox_bootstrap_config() {
    fn configure(builder: RuntimeBuilder, config: SandboxRuntimeBootstrapConfig) -> RuntimeBuilder {
        builder.with_sandbox_runtime_bootstrap(config)
    }

    let _ = configure;
}

#[test]
fn service_composition_uses_fenced_shared_store_and_passes_bootstrap_data() {
    let source = [
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/grpc.rs"))
            .expect("grpc composition source"),
        fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/grpc/chat_model.rs"),
        )
        .expect("grpc chat_model source"),
    ]
    .join("\n");

    assert!(source.contains("SqliteRuntimeStateStore::connect_v0200_fenced"));
    assert!(source.contains("with_sandbox_runtime_bootstrap"));
    assert_eq!(
        source.matches("with_sqlite_runtime_state_store").count(),
        1,
        "service composition must pass one already-opened shared pool",
    );
}

#[test]
fn absent_security_profile_is_preserved_as_fail_closed_configuration() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let resolved = zen_agent_service::config::resolve_service_config(
        Some("127.0.0.1:0".parse()?),
        Some(format!(
            "sqlite://{}",
            profile.path().join("state.sqlite3").to_string_lossy()
        )),
        Some(profile.path().to_path_buf()),
    )?;

    assert!(resolved.sandbox.is_none());
    assert!(resolved.approval.is_none());
    Ok(())
}

#[test]
fn invalid_sandbox_profile_stops_service_configuration_resolution() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let layout = zen_agent_core::LocalProfileLayout::from_profile_dir(profile.path());
    fs::write(
        &layout.service_config_path,
        serde_json::json!({
            "bind_address": "127.0.0.1:0",
            "chat_model": { "provider": "stub" },
            "sandbox": {
                "enabled": false,
                "unexpected_security_switch": true
            }
        })
        .to_string(),
    )?;

    let result = zen_agent_service::config::resolve_service_config(
        Some("127.0.0.1:0".parse()?),
        Some(layout.database_url()),
        Some(profile.path().to_path_buf()),
    );

    assert!(result.is_err());
    Ok(())
}
