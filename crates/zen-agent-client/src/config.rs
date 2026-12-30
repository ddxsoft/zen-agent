use crate::error::ClientError;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const PROFILE_DIR_NAME: &str = ".zen-agent";
const STATE_DB_NAME: &str = "state.sqlite3";
const SERVICE_CONFIG_NAME: &str = "service.json";
const CLIENT_CONFIG_NAME: &str = "client.json";

pub const DEFAULT_SERVICE_ENDPOINT: &str = "http://127.0.0.1:50051";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalProfileLayout {
    pub profile_dir: PathBuf,
    pub state_db_path: PathBuf,
    pub service_config_path: PathBuf,
    pub client_config_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientProfileConfig {
    pub service_endpoint: String,
}

impl LocalProfileLayout {
    pub fn workspace_local(root: impl AsRef<Path>) -> Self {
        let profile_dir = root.as_ref().join(PROFILE_DIR_NAME);
        Self::from_profile_dir(profile_dir)
    }

    pub fn from_profile_dir(profile_dir: impl AsRef<Path>) -> Self {
        let profile_dir = profile_dir.as_ref().to_path_buf();
        Self {
            state_db_path: profile_dir.join(STATE_DB_NAME),
            service_config_path: profile_dir.join(SERVICE_CONFIG_NAME),
            client_config_path: profile_dir.join(CLIENT_CONFIG_NAME),
            profile_dir,
        }
    }

    pub fn database_url(&self) -> String {
        let normalized = self.state_db_path.to_string_lossy().replace('\\', "/");
        format!("sqlite://{normalized}")
    }

    pub fn skills_dir(&self) -> PathBuf {
        self.profile_dir.join("skills")
    }
}

pub fn load_client_profile_config(path: &Path) -> anyhow::Result<Option<ClientProfileConfig>> {
    if !path.exists() {
        return Ok(None);
    }

    let raw = fs::read_to_string(path)?;
    if raw.trim().is_empty() {
        return Ok(None);
    }

    Ok(Some(serde_json::from_str(&raw)?))
}

pub fn default_profile_dir() -> PathBuf {
    PathBuf::from(PROFILE_DIR_NAME)
}

pub fn resolve_service_endpoint(
    explicit: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<String, ClientError> {
    if let Some(endpoint) = explicit {
        return Ok(endpoint);
    }

    if let Ok(endpoint) = env::var("ZEN_AGENT_ENDPOINT") {
        return Ok(endpoint);
    }

    let profile_dir = explicit_profile_dir.unwrap_or_else(default_profile_dir);
    let layout = LocalProfileLayout::from_profile_dir(profile_dir);
    if let Some(config) = load_client_profile_config(&layout.client_config_path).map_err(|err| {
        ClientError::InvalidEndpoint {
            endpoint: layout.client_config_path.display().to_string(),
            reason: err.to_string(),
        }
    })? {
        return Ok(config.service_endpoint);
    }

    Ok(DEFAULT_SERVICE_ENDPOINT.to_owned())
}

/// Panics only when default resolution path is broken; mirrors CLI/TUI API.
pub fn service_endpoint(explicit: Option<String>) -> String {
    resolve_service_endpoint(explicit, None)
        .expect("service endpoint resolution should succeed with default configuration")
}

/// Back-compat alias for bins that already call `service_endpoint_with_profile`.
pub fn service_endpoint_with_profile(
    explicit: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<String, ClientError> {
    resolve_service_endpoint(explicit, explicit_profile_dir)
}

fn is_symlink_or_reparse_metadata(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// Fail-closed validation and canonicalization of `[local_workbench].static_dir`
/// for client/CLI offline checks without pulling `zen-agent-core`.
pub fn validate_local_workbench_static_dir(
    raw: &str,
    profile_dir: &Path,
) -> anyhow::Result<PathBuf> {
    zen_agent_domain::validate_local_workbench_static_dir_syntax(raw)?;
    let raw_path = Path::new(raw);
    let candidate = if raw_path.is_absolute() {
        let mut cursor = PathBuf::new();
        for component in raw_path.components() {
            cursor.push(component.as_os_str());
            if matches!(component, std::path::Component::Normal(_)) {
                #[cfg(target_os = "macos")]
                if cursor == Path::new("/var") || cursor == Path::new("/tmp") {
                    continue;
                }
                let meta = fs::symlink_metadata(&cursor)
                    .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
                if is_symlink_or_reparse_metadata(&meta) {
                    anyhow::bail!("workbench.invalid_static_dir");
                }
            }
        }
        raw_path.to_path_buf()
    } else {
        let canonical_profile_dir = fs::canonicalize(profile_dir)
            .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
        let base = canonical_profile_dir
            .parent()
            .ok_or_else(|| anyhow::anyhow!("workbench.invalid_static_dir"))?;
        let mut cursor = base.to_path_buf();
        for component in raw_path.components() {
            match component {
                std::path::Component::CurDir => {}
                std::path::Component::Normal(seg) => {
                    cursor.push(seg);
                    let meta = fs::symlink_metadata(&cursor)
                        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
                    if is_symlink_or_reparse_metadata(&meta) {
                        anyhow::bail!("workbench.invalid_static_dir");
                    }
                }
                _ => anyhow::bail!("workbench.invalid_static_dir"),
            }
        }
        cursor
    };

    let dir_meta = fs::symlink_metadata(&candidate)
        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
    if is_symlink_or_reparse_metadata(&dir_meta) || !dir_meta.is_dir() {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    let canonical = fs::canonicalize(&candidate)
        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
    if zen_agent_domain::path_contains_sensitive_static_component(&canonical) {
        anyhow::bail!("workbench.invalid_static_dir");
    }

    let index_path = canonical.join("index.html");
    let index_meta = fs::symlink_metadata(&index_path)
        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
    if is_symlink_or_reparse_metadata(&index_meta) || !index_meta.is_file() {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    let canonical_index = fs::canonicalize(&index_path)
        .map_err(|_| anyhow::anyhow!("workbench.invalid_static_dir"))?;
    if !canonical_index.starts_with(&canonical) {
        anyhow::bail!("workbench.invalid_static_dir");
    }

    Ok(canonical)
}

/// Shared fail-closed validation for `[local_workbench]` in CLI offline diagnostics
/// without pulling `zen-agent-core`.
pub fn validate_local_workbench_profile(
    configured: &zen_agent_domain::LocalWorkbenchProfileConfig,
    bind_address: Option<std::net::SocketAddr>,
    mobile_http_listen_address: Option<std::net::SocketAddr>,
    profile_dir: Option<&Path>,
) -> anyhow::Result<(std::net::SocketAddr, Vec<String>, Option<PathBuf>)> {
    let (listen_address, allowed_origins) =
        zen_agent_domain::validate_local_workbench_profile_syntax(
            configured,
            bind_address,
            mobile_http_listen_address,
        )?;
    let static_dir = match configured.static_dir.as_deref() {
        Some(raw) => match profile_dir {
            Some(dir) => Some(validate_local_workbench_static_dir(raw, dir)?),
            None => {
                zen_agent_domain::validate_local_workbench_static_dir_syntax(raw)?;
                None
            }
        },
        None => None,
    };
    Ok((listen_address, allowed_origins, static_dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    fn run_in_endpoint_test_process(test_name: &str, endpoint: Option<&str>) -> bool {
        const CHILD_TEST: &str = "ZEN_AGENT_ENDPOINT_TEST_CHILD";
        if env::var(CHILD_TEST).as_deref() == Ok(test_name) {
            return false;
        }

        // Configure only the child: other tests may read the process environment concurrently.
        let mut command = std::process::Command::new(env::current_exe().expect("test executable"));
        command
            .args(["--exact", test_name, "--test-threads=1", "--nocapture"])
            .env(CHILD_TEST, test_name);
        match endpoint {
            Some(endpoint) => command.env("ZEN_AGENT_ENDPOINT", endpoint),
            None => command.env_remove("ZEN_AGENT_ENDPOINT"),
        };
        let output = command.output().expect("run isolated endpoint test");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("test result: ok. 1 passed;"),
            "isolated test {test_name} failed or was not discovered: {}\n{stdout}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr),
        );
        true
    }

    #[test]
    fn resolve_service_endpoint_handles_missing_whitespace_valid_and_invalid_client_config() {
        if run_in_endpoint_test_process(
            "config::tests::resolve_service_endpoint_handles_missing_whitespace_valid_and_invalid_client_config",
            None,
        ) {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let profile_dir = temp.path().join(".zen-agent");
        fs::create_dir_all(&profile_dir).expect("create profile dir");
        let client_config_path = profile_dir.join("client.json");

        // 1. Missing client.json falls back to DEFAULT_SERVICE_ENDPOINT
        let missing_endpoint =
            resolve_service_endpoint(None, Some(profile_dir.clone())).expect("missing config ok");
        assert_eq!(missing_endpoint, DEFAULT_SERVICE_ENDPOINT);

        // 2. Empty / whitespace-only client.json falls back to DEFAULT_SERVICE_ENDPOINT
        fs::write(&client_config_path, "   \n\t  ").expect("write whitespace config");
        let empty_endpoint =
            resolve_service_endpoint(None, Some(profile_dir.clone())).expect("empty config ok");
        assert_eq!(empty_endpoint, DEFAULT_SERVICE_ENDPOINT);

        // 3. Valid client.json resolves configured service_endpoint
        fs::write(
            &client_config_path,
            r#"{"service_endpoint":"http://127.0.0.1:61234"}"#,
        )
        .expect("write valid config");
        let configured_endpoint =
            resolve_service_endpoint(None, Some(profile_dir.clone())).expect("valid config ok");
        assert_eq!(configured_endpoint, "http://127.0.0.1:61234");

        // 4. Invalid JSON or missing service_endpoint fails closed with ClientError::InvalidEndpoint
        fs::write(&client_config_path, "{invalid json").expect("write invalid json");
        let invalid_err = resolve_service_endpoint(None, Some(profile_dir.clone()))
            .expect_err("invalid json must fail");
        assert!(matches!(invalid_err, ClientError::InvalidEndpoint { .. }));

        fs::write(&client_config_path, r#"{"unexpected":"field"}"#)
            .expect("write missing service_endpoint json");
        let missing_field_err = resolve_service_endpoint(None, Some(profile_dir))
            .expect_err("missing service_endpoint field must fail");
        assert!(matches!(
            missing_field_err,
            ClientError::InvalidEndpoint { .. }
        ));
    }

    #[test]
    fn resolve_service_endpoint_prefers_explicit_then_environment_over_client_config() {
        const ENV_ENDPOINT: &str = "http://127.0.0.1:61235";
        if run_in_endpoint_test_process(
            "config::tests::resolve_service_endpoint_prefers_explicit_then_environment_over_client_config",
            Some(ENV_ENDPOINT),
        ) {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let layout = LocalProfileLayout::from_profile_dir(temp.path());
        fs::write(
            &layout.client_config_path,
            r#"{"service_endpoint":"http://127.0.0.1:61234"}"#,
        )
        .expect("write client config");
        assert_eq!(
            resolve_service_endpoint(None, Some(layout.profile_dir.clone())).expect("environment"),
            ENV_ENDPOINT,
        );
        fs::write(&layout.client_config_path, "{invalid json").expect("write invalid config");
        assert_eq!(
            resolve_service_endpoint(None, Some(layout.profile_dir.clone())).expect("environment"),
            ENV_ENDPOINT,
        );
        assert_eq!(
            resolve_service_endpoint(
                Some("http://127.0.0.1:61236".to_owned()),
                Some(layout.profile_dir),
            )
            .expect("explicit endpoint"),
            "http://127.0.0.1:61236",
        );
    }

    #[test]
    fn local_profile_layout_and_loader_preserve_client_json_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let layout = LocalProfileLayout::workspace_local(temp.path());
        assert_eq!(layout.profile_dir, temp.path().join(".zen-agent"));
        assert_eq!(
            layout.state_db_path,
            temp.path().join(".zen-agent").join("state.sqlite3")
        );
        assert_eq!(
            layout.service_config_path,
            temp.path().join(".zen-agent").join("service.json")
        );
        assert_eq!(
            layout.client_config_path,
            temp.path().join(".zen-agent").join("client.json")
        );
        assert_eq!(
            layout.skills_dir(),
            temp.path().join(".zen-agent").join("skills")
        );
        assert!(layout.database_url().starts_with("sqlite://"));
        assert!(layout.database_url().ends_with("/.zen-agent/state.sqlite3"));

        assert_eq!(
            load_client_profile_config(&layout.client_config_path).expect("missing file ok"),
            None
        );
        fs::create_dir_all(&layout.profile_dir).expect("create profile dir");
        fs::write(&layout.client_config_path, " \n ").expect("write whitespace");
        assert_eq!(
            load_client_profile_config(&layout.client_config_path).expect("whitespace file ok"),
            None
        );
        fs::write(
            &layout.client_config_path,
            r#"{"service_endpoint":"http://127.0.0.1:50099"}"#,
        )
        .expect("write client.json");
        assert_eq!(
            load_client_profile_config(&layout.client_config_path).expect("valid file ok"),
            Some(ClientProfileConfig {
                service_endpoint: "http://127.0.0.1:50099".to_owned(),
            })
        );
    }

    #[test]
    fn client_and_cli_doctor_normal_dependencies_do_not_pull_zen_agent_core() {
        let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace_root = crate_root.join("../..");

        let client_manifest =
            fs::read_to_string(crate_root.join("Cargo.toml")).expect("read client Cargo.toml");
        assert!(
            !client_manifest.contains("zen-agent-core"),
            "zen-agent-client Cargo.toml must not depend on zen-agent-core"
        );

        let cli_manifest = fs::read_to_string(workspace_root.join("bins/zen-agent-cli/Cargo.toml"))
            .expect("read cli Cargo.toml");
        let (cli_normal_deps, _) = cli_manifest
            .split_once("[dev-dependencies]")
            .expect("cli Cargo.toml must separate dev-dependencies");
        assert!(
            !cli_normal_deps.contains("zen-agent-core"),
            "zen-agent-cli normal [dependencies] must not depend on zen-agent-core"
        );

        let doctor_source =
            fs::read_to_string(workspace_root.join("bins/zen-agent-cli/src/doctor.rs"))
                .expect("read cli doctor.rs");
        assert!(
            !doctor_source.contains("zen_agent_core"),
            "zen-agent-cli doctor.rs must not import zen_agent_core directly"
        );
    }

    #[test]
    fn terminal_dev_service_dependencies_disable_default_embeddings_feature() {
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for rel in [
            "bins/zen-agent-cli/Cargo.toml",
            "crates/zen-agent-tui-app/Cargo.toml",
            "bins/zen-agent-acp/Cargo.toml",
        ] {
            let manifest = fs::read_to_string(workspace_root.join(rel))
                .unwrap_or_else(|err| panic!("failed to read {rel}: {err}"));
            let (_, dev_deps) = manifest
                .split_once("[dev-dependencies]")
                .unwrap_or_else(|| panic!("{rel} must separate [dev-dependencies]"));
            let service_line = dev_deps
                .lines()
                .find(|line| line.trim_start().starts_with("zen-agent-service ="))
                .unwrap_or_else(|| panic!("{rel} missing dev zen-agent-service line"));
            assert!(
                service_line.contains("default-features = false"),
                "{rel} dev dependency on zen-agent-service must set default-features = false to prevent local-embeddings feature unification: {service_line}"
            );
        }
    }
}
