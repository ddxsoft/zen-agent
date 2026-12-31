//! Edition-aware secret backend construction shared by `serve`, `repository-credential`,
//! and `check-team-deployment`.
//!
//! - `zen-team` (headless Linux): always uses [`EncryptedFileSecretBackend`] (systemd
//!   `CREDENTIALS_DIRECTORY` / `0600` KEK, zero desktop keyring dependency).
//! - `zen-personal` on Windows/macOS: uses [`KeyringProtectedSecretBackend`].
//! - `zen-personal` on Linux: prefers desktop Keyring when a D-Bus desktop session is active
//!   and no explicit headless KEK/secrets override is configured, falling back to
//!   [`EncryptedFileSecretBackend`] in headless environments (`DE01`).

use anyhow::Result;
use std::path::Path;
#[cfg(any(target_os = "linux", not(feature = "edition-personal")))]
use zen_agent_adapters::EncryptedFileSecretBackend;
use zen_agent_adapters::{EncryptedFileSecretConfig, DEFAULT_SYSTEM_SECRETS_PATH};

/// Object-safe wrapper over [`zen_agent_adapters::ProtectedSecretBackend`] for runtime
/// injection in service controls and unit tests.
#[async_trait::async_trait]
pub trait DynProtectedSecretBackend: Send + Sync + 'static {
    async fn set_secret(&self, account: &str, secret: &str) -> Result<()>;
    async fn get_secret(&self, account: &str) -> Result<Option<String>>;
    async fn delete_secret(&self, account: &str) -> Result<()>;
}

#[async_trait::async_trait]
impl<T: zen_agent_adapters::ProtectedSecretBackend> DynProtectedSecretBackend for T {
    async fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        zen_agent_adapters::ProtectedSecretBackend::set_secret(self, account, secret).await
    }

    async fn get_secret(&self, account: &str) -> Result<Option<String>> {
        zen_agent_adapters::ProtectedSecretBackend::get_secret(self, account).await
    }

    async fn delete_secret(&self, account: &str) -> Result<()> {
        zen_agent_adapters::ProtectedSecretBackend::delete_secret(self, account).await
    }
}

#[cfg(any(
    not(feature = "edition-personal"),
    all(target_os = "linux", feature = "edition-team")
))]
pub type ServerSecretBackend = EncryptedFileSecretBackend;

#[cfg(all(not(target_os = "linux"), feature = "edition-personal"))]
pub type ServerSecretBackend = zen_agent_adapters::KeyringProtectedSecretBackend;

#[cfg(all(
    target_os = "linux",
    feature = "edition-personal",
    not(feature = "edition-team")
))]
#[derive(Clone)]
pub enum ServerSecretBackend {
    Keyring(zen_agent_adapters::KeyringProtectedSecretBackend),
    EncryptedFile(EncryptedFileSecretBackend),
}

#[cfg(all(
    target_os = "linux",
    feature = "edition-personal",
    not(feature = "edition-team")
))]
#[async_trait::async_trait]
impl zen_agent_adapters::ProtectedSecretBackend for ServerSecretBackend {
    async fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        match self {
            Self::Keyring(backend) => backend.set_secret(account, secret).await,
            Self::EncryptedFile(backend) => backend.set_secret(account, secret).await,
        }
    }

    async fn get_secret(&self, account: &str) -> Result<Option<String>> {
        match self {
            Self::Keyring(backend) => backend.get_secret(account).await,
            Self::EncryptedFile(backend) => backend.get_secret(account).await,
        }
    }

    async fn delete_secret(&self, account: &str) -> Result<()> {
        match self {
            Self::Keyring(backend) => backend.delete_secret(account).await,
            Self::EncryptedFile(backend) => backend.delete_secret(account).await,
        }
    }
}

pub fn encrypted_config_for_profile_dir(profile_dir: &Path) -> EncryptedFileSecretConfig {
    EncryptedFileSecretConfig::for_profile_dir(profile_dir)
}

#[cfg(any(
    not(feature = "edition-personal"),
    all(target_os = "linux", feature = "edition-team")
))]
pub fn build_for_profile_dir(profile_dir: &Path) -> Result<ServerSecretBackend> {
    let backend = EncryptedFileSecretBackend::new(encrypted_config_for_profile_dir(profile_dir));
    backend.validate_existing_if_present()?;
    Ok(backend)
}

#[cfg(all(not(target_os = "linux"), feature = "edition-personal"))]
pub fn build_for_profile_dir(_profile_dir: &Path) -> Result<ServerSecretBackend> {
    Ok(zen_agent_adapters::KeyringProtectedSecretBackend)
}

#[cfg(all(
    target_os = "linux",
    feature = "edition-personal",
    not(feature = "edition-team")
))]
pub fn build_for_profile_dir(profile_dir: &Path) -> Result<ServerSecretBackend> {
    let has_explicit_headless_override = std::env::var_os(zen_agent_adapters::ENV_SECRET_KEK_PATH)
        .is_some()
        || std::env::var_os(zen_agent_adapters::ENV_SECRETS_FILE).is_some()
        || std::env::var_os("CREDENTIALS_DIRECTORY").is_some()
        || profile_dir.join("secret.kek").is_file();
    let has_desktop_session =
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|value| !value.is_empty());
    if has_desktop_session && !has_explicit_headless_override {
        return Ok(ServerSecretBackend::Keyring(
            zen_agent_adapters::KeyringProtectedSecretBackend,
        ));
    }
    let backend = EncryptedFileSecretBackend::new(encrypted_config_for_profile_dir(profile_dir));
    backend.validate_existing_if_present()?;
    Ok(ServerSecretBackend::EncryptedFile(backend))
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
