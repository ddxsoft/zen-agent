//! Edition-specific configuration profile loaders separated from shared config primitives.
//!
//! - [`team_profile`]: Linux FHS team server loader (`auth.mode = team_enforced`, never falls back
//!   to workspace-local `.zen-agent/`).
//! - [`personal_profile`]: Cross-platform single-user local workspace loader (`.zen-agent/`,
//!   `auth.mode = local_dev_single_user`, rejects team/Feishu server configs).

use crate::{
    initialize_personal_local_profile, AuthMode, ClientProfileConfig, LocalProfileLayout,
    ServiceProfileConfig,
};
use anyhow::{bail, ensure, Context, Result};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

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

    /// Canonical Linux FHS directory and file layout for a `zen-team` deployment node.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TeamProfileLayout {
        pub config_dir: PathBuf,
        pub data_dir: PathBuf,
        pub workspaces_dir: PathBuf,
        pub service_config_path: PathBuf,
        pub state_db_path: PathBuf,
    }

    impl TeamProfileLayout {
        /// Returns the default Linux FHS paths for a production `zen-team` node.
        pub fn default_fhs() -> Self {
            Self::from_dirs(
                DEFAULT_TEAM_CONFIG_DIR,
                DEFAULT_TEAM_DATA_DIR,
                DEFAULT_TEAM_WORKSPACES_DIR,
            )
        }

        /// Builds a team layout from explicit config, state data, and workspaces directories.
        pub fn from_dirs(
            config_dir: impl AsRef<Path>,
            data_dir: impl AsRef<Path>,
            workspaces_dir: impl AsRef<Path>,
        ) -> Self {
            let config_dir = config_dir.as_ref().to_path_buf();
            let data_dir = data_dir.as_ref().to_path_buf();
            let workspaces_dir = workspaces_dir.as_ref().to_path_buf();
            Self {
                service_config_path: config_dir.join("service.json"),
                state_db_path: data_dir.join("runtime-v0200.sqlite3"),
                config_dir,
                data_dir,
                workspaces_dir,
            }
        }

        /// Formats the SQLite connection URL for `state_db_path`.
        pub fn database_url(&self) -> String {
            let normalized = self.state_db_path.to_string_lossy().replace('\\', "/");
            format!("sqlite://{normalized}")
        }
    }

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
        config.validate_security()?;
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
        config.validate_security()?;
        Ok(Some(config))
    }

    /// Loads an optional `client.json` from a personal profile directory with fail-closed
    /// rejection of empty files, malformed JSON, or blank `service_endpoint`.
    pub fn load_personal_client_profile_config(
        profile_dir: &Path,
    ) -> Result<Option<ClientProfileConfig>> {
        let config_path = profile_dir.join("client.json");
        let raw = match std::fs::read_to_string(&config_path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("failed to read `{}`", config_path.display()));
            }
        };
        if raw.trim().is_empty() {
            bail!(
                "client.json at `{}` is empty; repair or remove the corrupted configuration file",
                config_path.display()
            );
        }
        let parsed: ClientProfileConfig = serde_json::from_str(&raw)
            .with_context(|| format!("invalid JSON in `{}`", config_path.display()))?;
        ensure!(
            !parsed.service_endpoint.trim().is_empty(),
            "client.json at `{}` must define a non-empty service_endpoint",
            config_path.display()
        );
        Ok(Some(parsed))
    }
}

#[cfg(test)]
mod tests {
    use super::personal_profile::{
        initialize_personal_profile, load_personal_client_profile_config,
        load_personal_service_profile_config,
    };
    use super::team_profile::{
        load_team_service_profile_config, TeamProfileLayout, DEFAULT_TEAM_CONFIG_DIR,
        DEFAULT_TEAM_DATA_DIR, DEFAULT_TEAM_WORKSPACES_DIR,
    };
    use crate::AuthMode;
    use std::fs;
    use std::path::Path;

    #[test]
    fn team_profile_layout_exposes_fhs_defaults_and_custom_paths() {
        let fhs = TeamProfileLayout::default_fhs();
        assert_eq!(fhs.config_dir, Path::new(DEFAULT_TEAM_CONFIG_DIR));
        assert_eq!(fhs.data_dir, Path::new(DEFAULT_TEAM_DATA_DIR));
        assert_eq!(fhs.workspaces_dir, Path::new(DEFAULT_TEAM_WORKSPACES_DIR));
        assert_eq!(
            fhs.service_config_path,
            Path::new("/etc/zen-agent/service.json")
        );
        assert_eq!(
            fhs.state_db_path,
            Path::new("/var/lib/zen-agent/team/runtime-v0200.sqlite3")
        );
        assert_eq!(
            fhs.database_url(),
            "sqlite:///var/lib/zen-agent/team/runtime-v0200.sqlite3"
        );

        let custom = TeamProfileLayout::from_dirs("/srv/etc", "/srv/data", "/srv/ws");
        assert_eq!(
            custom.service_config_path,
            Path::new("/srv/etc/service.json")
        );
        assert_eq!(
            custom.database_url(),
            "sqlite:///srv/data/runtime-v0200.sqlite3"
        );
    }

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

        // Invalid public_origin (path suffix or unsupported scheme) must fail closed.
        for bad_origin in [
            "ftp://zen.example.com",
            "https://zen.example.com/subpath",
            "not-a-url",
        ] {
            let invalid_origin = tempfile::tempdir().unwrap();
            fs::write(
                invalid_origin.path().join("service.json"),
                format!(
                    r#"{{"bind_address":"127.0.0.1:50051","auth":{{"mode":"team_enforced","public_origin":"{bad_origin}"}},"chat_model":{{"provider":"stub"}}}}"#
                ),
            )
            .unwrap();
            assert!(
                load_team_service_profile_config(invalid_origin.path()).is_err(),
                "invalid public_origin `{bad_origin}` must be rejected"
            );
        }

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

        // Feishu team channel configuration must be rejected in personal mode.
        let feishu_dir = tempfile::tempdir().unwrap();
        fs::write(
            feishu_dir.path().join("service.json"),
            r#"{"bind_address":"127.0.0.1:50051","auth":{"mode":"local_dev_single_user"},"feishu":{"app_id":"cli_x","tenant_key":"t_x","app_secret_ref":"env:FEISHU_SECRET","verification_token_ref":"env:FEISHU_TOKEN","callback_public_url":"https://zen.example.com/webhook/feishu"},"chat_model":{"provider":"stub"}}"#,
        )
        .unwrap();
        let err = load_personal_service_profile_config(feishu_dir.path()).unwrap_err();
        assert!(err.to_string().contains("Feishu"));

        // Strict client.json loader accepts initialized profile, handles absent file, and rejects empty/blank.
        let client_cfg = load_personal_client_profile_config(&layout.profile_dir)
            .unwrap()
            .expect("client.json exists");
        assert!(!client_cfg.service_endpoint.is_empty());
        assert!(load_personal_client_profile_config(absent.path())
            .unwrap()
            .is_none());

        let empty_client = tempfile::tempdir().unwrap();
        fs::write(empty_client.path().join("client.json"), "  \n").unwrap();
        assert!(load_personal_client_profile_config(empty_client.path())
            .unwrap_err()
            .to_string()
            .contains("is empty"));

        let blank_endpoint = tempfile::tempdir().unwrap();
        fs::write(
            blank_endpoint.path().join("client.json"),
            r#"{"service_endpoint":"   "}"#,
        )
        .unwrap();
        assert!(load_personal_client_profile_config(blank_endpoint.path())
            .unwrap_err()
            .to_string()
            .contains("service_endpoint"));

        // Edition loaders must invoke ServiceProfileConfig::validate_security() (no bypass).
        let insecure_personal = tempfile::tempdir().unwrap();
        let mut personal_cfg = load_personal_service_profile_config(&layout.profile_dir)
            .unwrap()
            .expect("initialized personal service.json");
        personal_cfg
            .sandbox
            .as_mut()
            .expect("sandbox configured")
            .host_elevation = Some(crate::HostElevationProfileConfig {
            enabled: true,
            interactive_only: true,
            approval_scope: zen_agent_domain::ApprovalScope::Once,
            allowed_operations: Vec::new(),
        });
        fs::write(
            insecure_personal.path().join("service.json"),
            serde_json::to_vec_pretty(&personal_cfg).unwrap(),
        )
        .unwrap();
        assert!(
            load_personal_service_profile_config(insecure_personal.path())
                .unwrap_err()
                .to_string()
                .contains("host_elevation")
        );

        let insecure_team = tempfile::tempdir().unwrap();
        let mut team_cfg = personal_cfg;
        team_cfg.auth = Some(crate::AuthProfileConfig {
            mode: AuthMode::TeamEnforced,
            public_origin: Some("https://zen.example.com".to_owned()),
            ..crate::AuthProfileConfig::local_dev()
        });
        fs::write(
            insecure_team.path().join("service.json"),
            serde_json::to_vec_pretty(&team_cfg).unwrap(),
        )
        .unwrap();
        assert!(load_team_service_profile_config(insecure_team.path())
            .unwrap_err()
            .to_string()
            .contains("host_elevation"));
    }
}
