//! Edition-specific configuration profile loaders separated from shared config primitives.
//!
//! - [`team_profile`]: Linux FHS team server loader (`auth.mode = team_enforced`, never falls back
//!   to workspace-local `.zen-agent/`).
//! - [`personal_profile`]: Cross-platform single-user local workspace loader (`.zen-agent/`,
//!   `auth.mode = local_dev_single_user`, rejects team/Feishu server configs).

use crate::{
    initialize_personal_local_profile, AuthMode, LocalProfileLayout, ServiceProfileConfig,
};
use anyhow::{bail, ensure, Context, Result};
use std::net::SocketAddr;
use std::path::Path;

fn load_strict_service_profile_json(config_path: &Path) -> Result<Option<ServiceProfileConfig>> {
    let raw = match std::fs::read_to_string(config_path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(err).with_context(|| format!("failed to read `{}`", config_path.display()));
        }
    };
    if raw.trim().is_empty() {
        bail!(
            "service.json at `{}` is empty; repair or remove the corrupted configuration file",
            config_path.display()
        );
    }
    let parsed: ServiceProfileConfig = serde_json::from_str(&raw)
        .with_context(|| format!("invalid JSON in `{}`", config_path.display()))?;
    Ok(Some(parsed))
}

fn validate_loopback_bind_address(raw: &str, edition: &str) -> Result<()> {
    let addr: SocketAddr = raw
        .parse()
        .with_context(|| format!("{edition} service.json has invalid bind_address `{raw}`"))?;
    ensure!(
        addr.ip().is_loopback(),
        "{edition} requires loopback bind_address (got `{raw}`)"
    );
    Ok(())
}

/// Configuration loader and FHS defaults for the `zen-team` Linux small-team server edition.
pub mod team_profile {
    use super::*;

    /// Canonical FHS configuration directory for team nodes.
    pub const DEFAULT_TEAM_CONFIG_DIR: &str = "/etc/zen-agent";
    /// Canonical FHS state/database directory for team nodes.
    pub const DEFAULT_TEAM_DATA_DIR: &str = "/var/lib/zen-agent/team";
    /// Canonical dedicated mount point for isolated team session workspaces.
    pub const DEFAULT_TEAM_WORKSPACES_DIR: &str = "/var/lib/zen-agent/workspaces";

    /// Loads `service.json` from an explicit team profile directory with fail-closed validation.
    ///
    /// Unlike personal mode, missing `service.json` is an error and never falls back to
    /// workspace-local `.zen-agent/` defaults.
    pub fn load_team_service_profile_config(profile_dir: &Path) -> Result<ServiceProfileConfig> {
        let config_path = profile_dir.join("service.json");
        let Some(config) = load_strict_service_profile_json(&config_path)? else {
            bail!(
                "missing team service.json in `{}`; zen-team never falls back to workspace-local .zen-agent defaults",
                profile_dir.display()
            );
        };
        validate_loopback_bind_address(&config.bind_address, "zen-team")?;
        let auth = config.auth.as_ref().ok_or_else(|| {
            anyhow::anyhow!("zen-team requires explicit auth.mode = team_enforced in service.json")
        })?;
        ensure!(
            auth.mode == AuthMode::TeamEnforced,
            "zen-team requires auth.mode = team_enforced; use zen-personal for local_dev_single_user mode"
        );
        let has_feishu_login = config
            .feishu
            .as_ref()
            .and_then(|feishu| feishu.login.as_ref())
            .is_some();
        ensure!(
            auth.public_origin.is_some() || has_feishu_login,
            "zen-team requires explicit auth.public_origin when feishu.login is not configured"
        );
        auth.validated_public_origin()?;
        Ok(config)
    }
}

/// Configuration loader and workspace-local defaults for the `zen-personal` single-user edition.
pub mod personal_profile {
    use super::*;

    /// Canonical workspace-local profile directory name for single-user runs.
    pub const DEFAULT_PERSONAL_PROFILE_DIR_NAME: &str = ".zen-agent";

    /// Initializes a workspace-local `.zen-agent/` profile layout for `zen-personal`
    /// with Docker-free native local sandbox and supervised approvals preconfigured.
    pub fn initialize_personal_profile(root_dir: &Path) -> Result<LocalProfileLayout> {
        initialize_personal_local_profile(root_dir)
    }

    /// Loads an optional `service.json` from a personal profile directory with fail-closed
    /// rejection of team server configurations, missing auth blocks, non-loopback listeners,
    /// or corrupted empty files.
    pub fn load_personal_service_profile_config(
        profile_dir: &Path,
    ) -> Result<Option<ServiceProfileConfig>> {
        let config_path = profile_dir.join("service.json");
        let Some(config) = load_strict_service_profile_json(&config_path)? else {
            return Ok(None);
        };
        validate_loopback_bind_address(&config.bind_address, "zen-personal")?;
        let auth = config.auth.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "zen-personal requires explicit auth.mode = local_dev_single_user in service.json"
            )
        })?;
        ensure!(
            auth.mode == AuthMode::LocalDevSingleUser,
            "zen-personal only supports auth.mode = local_dev_single_user; use zen-team for team_enforced mode"
        );
        ensure!(
            config.feishu.is_none(),
            "zen-personal does not support Feishu team channel configuration; use zen-team"
        );
        Ok(Some(config))
    }
}

#[cfg(test)]
mod tests {
    use super::personal_profile::{
        initialize_personal_profile, load_personal_service_profile_config,
    };
    use super::team_profile::{
        load_team_service_profile_config, DEFAULT_TEAM_CONFIG_DIR, DEFAULT_TEAM_DATA_DIR,
        DEFAULT_TEAM_WORKSPACES_DIR,
    };
    use crate::AuthMode;
    use std::fs;

    #[test]
    fn team_profile_loader_requires_existing_team_enforced_config() {
        assert_eq!(DEFAULT_TEAM_CONFIG_DIR, "/etc/zen-agent");
        assert_eq!(DEFAULT_TEAM_DATA_DIR, "/var/lib/zen-agent/team");
        assert_eq!(DEFAULT_TEAM_WORKSPACES_DIR, "/var/lib/zen-agent/workspaces");

        let empty = tempfile::tempdir().unwrap();
        let err = load_team_service_profile_config(empty.path()).unwrap_err();
        assert!(err.to_string().contains("missing team service.json"));

        // Empty/truncated file must be rejected as corrupted, not misreported as missing.
        let truncated = tempfile::tempdir().unwrap();
        fs::write(truncated.path().join("service.json"), "   \n").unwrap();
        let err = load_team_service_profile_config(truncated.path()).unwrap_err();
        assert!(err.to_string().contains("is empty"));

        let local = tempfile::tempdir().unwrap();
        fs::write(
            local.path().join("service.json"),
            r#"{"bind_address":"127.0.0.1:50051","auth":{"mode":"local_dev_single_user"},"chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        let err = load_team_service_profile_config(local.path()).unwrap_err();
        assert!(err.to_string().contains("team_enforced"));

        // Non-loopback bind_address must fail closed.
        let non_loopback = tempfile::tempdir().unwrap();
        fs::write(
            non_loopback.path().join("service.json"),
            r#"{"bind_address":"0.0.0.0:50051","auth":{"mode":"team_enforced","public_origin":"https://zen.example.com"},"chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        let err = load_team_service_profile_config(non_loopback.path()).unwrap_err();
        assert!(err.to_string().contains("loopback"));

        // Missing public_origin without feishu.login must fail closed.
        let missing_origin = tempfile::tempdir().unwrap();
        fs::write(
            missing_origin.path().join("service.json"),
            r#"{"bind_address":"127.0.0.1:50051","auth":{"mode":"team_enforced"},"chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        let err = load_team_service_profile_config(missing_origin.path()).unwrap_err();
        assert!(err.to_string().contains("public_origin"));

        let team = tempfile::tempdir().unwrap();
        fs::write(
            team.path().join("service.json"),
            r#"{"bind_address":"127.0.0.1:50051","auth":{"mode":"team_enforced","public_origin":"https://zen.example.com"},"chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        let cfg = load_team_service_profile_config(team.path()).unwrap();
        assert_eq!(cfg.auth.unwrap().mode, AuthMode::TeamEnforced);
    }

    #[test]
    fn personal_profile_loader_accepts_initialized_local_profile_and_rejects_invalid_configs() {
        let root = tempfile::tempdir().unwrap();
        let layout = initialize_personal_profile(root.path()).unwrap();
        let loaded = load_personal_service_profile_config(&layout.profile_dir)
            .unwrap()
            .expect("service.json exists");
        assert_eq!(loaded.auth.unwrap().mode, AuthMode::LocalDevSingleUser);

        // Absent service.json returns Ok(None), while empty file fails closed.
        let absent = tempfile::tempdir().unwrap();
        assert!(load_personal_service_profile_config(absent.path())
            .unwrap()
            .is_none());
        let empty_file = tempfile::tempdir().unwrap();
        fs::write(empty_file.path().join("service.json"), "").unwrap();
        assert!(load_personal_service_profile_config(empty_file.path())
            .unwrap_err()
            .to_string()
            .contains("is empty"));

        // Missing auth block must fail closed.
        let no_auth = tempfile::tempdir().unwrap();
        fs::write(
            no_auth.path().join("service.json"),
            r#"{"bind_address":"127.0.0.1:50051","chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        assert!(load_personal_service_profile_config(no_auth.path())
            .unwrap_err()
            .to_string()
            .contains("local_dev_single_user"));

        // Non-loopback bind_address must fail closed.
        let non_loopback = tempfile::tempdir().unwrap();
        fs::write(
            non_loopback.path().join("service.json"),
            r#"{"bind_address":"0.0.0.0:50051","auth":{"mode":"local_dev_single_user"},"chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        assert!(load_personal_service_profile_config(non_loopback.path())
            .unwrap_err()
            .to_string()
            .contains("loopback"));

        let team = tempfile::tempdir().unwrap();
        fs::write(
            team.path().join("service.json"),
            r#"{"bind_address":"127.0.0.1:50051","auth":{"mode":"team_enforced","public_origin":"https://zen.example.com"},"chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        let err = load_personal_service_profile_config(team.path()).unwrap_err();
        assert!(err.to_string().contains("local_dev_single_user"));
    }
}
