//! Edition-specific configuration profile loaders separated from shared config primitives.
//!
//! - [`team_profile`]: Linux FHS team server loader (`auth.mode = team_enforced`, never falls back
//!   to workspace-local `.zen-agent/`).
//! - [`personal_profile`]: Cross-platform single-user local workspace loader (`.zen-agent/`,
//!   `auth.mode = local_dev_single_user`, rejects team/Feishu server configs).

use crate::{
    initialize_personal_local_profile, load_service_profile_config, AuthMode, LocalProfileLayout,
    ServiceProfileConfig,
};
use anyhow::{bail, ensure, Result};
use std::path::Path;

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
        let Some(config) = load_service_profile_config(&config_path)? else {
            bail!(
                "missing team service.json in `{}`; zen-team never falls back to workspace-local .zen-agent defaults",
                profile_dir.display()
            );
        };
        let auth = config.auth.as_ref().ok_or_else(|| {
            anyhow::anyhow!("zen-team requires explicit auth.mode = team_enforced in service.json")
        })?;
        ensure!(
            auth.mode == AuthMode::TeamEnforced,
            "zen-team requires auth.mode = team_enforced; use zen-personal for local_dev_single_user mode"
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
    /// rejection of team server configurations.
    pub fn load_personal_service_profile_config(
        profile_dir: &Path,
    ) -> Result<Option<ServiceProfileConfig>> {
        let config_path = profile_dir.join("service.json");
        let Some(config) = load_service_profile_config(&config_path)? else {
            return Ok(None);
        };
        if let Some(auth) = &config.auth {
            ensure!(
                auth.mode == AuthMode::LocalDevSingleUser,
                "zen-personal only supports auth.mode = local_dev_single_user; use zen-team for team_enforced mode"
            );
        }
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

        let local = tempfile::tempdir().unwrap();
        fs::write(
            local.path().join("service.json"),
            r#"{"bind_address":"127.0.0.1:50051","auth":{"mode":"local_dev_single_user"},"chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        let err = load_team_service_profile_config(local.path()).unwrap_err();
        assert!(err.to_string().contains("team_enforced"));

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
    fn personal_profile_loader_accepts_initialized_local_profile_and_rejects_team() {
        let root = tempfile::tempdir().unwrap();
        let layout = initialize_personal_profile(root.path()).unwrap();
        let loaded = load_personal_service_profile_config(&layout.profile_dir)
            .unwrap()
            .expect("service.json exists");
        assert_eq!(loaded.auth.unwrap().mode, AuthMode::LocalDevSingleUser);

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
