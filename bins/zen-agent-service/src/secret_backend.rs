//! Linux headless server secret backend construction shared by `serve`, `repository-credential`,
//! and `check-team-deployment`.

use anyhow::Result;
use std::path::Path;
#[cfg(any(target_os = "linux", not(feature = "edition-personal")))]
use zen_agent_adapters::EncryptedFileSecretBackend;
use zen_agent_adapters::{EncryptedFileSecretConfig, DEFAULT_SYSTEM_SECRETS_PATH};

#[cfg(any(target_os = "linux", not(feature = "edition-personal")))]
pub type ServerSecretBackend = EncryptedFileSecretBackend;

#[cfg(all(not(target_os = "linux"), feature = "edition-personal"))]
pub type ServerSecretBackend = zen_agent_adapters::KeyringProtectedSecretBackend;

pub fn encrypted_config_for_profile_dir(profile_dir: &Path) -> EncryptedFileSecretConfig {
    EncryptedFileSecretConfig::for_profile_dir(profile_dir)
}

#[cfg(any(target_os = "linux", not(feature = "edition-personal")))]
pub fn build_for_profile_dir(profile_dir: &Path) -> Result<ServerSecretBackend> {
    let backend = EncryptedFileSecretBackend::new(encrypted_config_for_profile_dir(profile_dir));
    backend.validate_existing_if_present()?;
    Ok(backend)
}

#[cfg(all(not(target_os = "linux"), feature = "edition-personal"))]
pub fn build_for_profile_dir(_profile_dir: &Path) -> Result<ServerSecretBackend> {
    Ok(zen_agent_adapters::KeyringProtectedSecretBackend)
}

pub fn build_for_database_url(
    database_url: &str,
    explicit_profile_dir: Option<&Path>,
) -> Result<ServerSecretBackend> {
    let profile_dir = match explicit_profile_dir {
        Some(dir) => dir.to_path_buf(),
        None => crate::grpc::sqlite_database_path(database_url)
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| {
                Path::new(DEFAULT_SYSTEM_SECRETS_PATH)
                    .parent()
                    .unwrap_or_else(|| Path::new("/var/lib/zen-agent/team"))
                    .to_path_buf()
            }),
    };
    build_for_profile_dir(&profile_dir)
}
