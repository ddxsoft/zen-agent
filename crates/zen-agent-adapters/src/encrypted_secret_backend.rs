//! Headless Linux encrypted-file implementation of `ProtectedSecretBackend`.
//!
//! Master key (KEK) discovery order:
//! 1. `$CREDENTIALS_DIRECTORY/zen-secret-kek` (systemd `LoadCredentialEncrypted=` / `LoadCredential=`)
//! 2. Explicit `kek_path` candidates (e.g., `$ZEN_AGENT_SECRET_KEK_PATH`, `<profile_dir>/secret.kek`,
//!    or `/etc/zen-agent/secret.kek`)
//!
//! Any candidate KEK file whose permissions expose group/other bits (`mode & 0o077 != 0`), whose
//! owner UID does not match the current effective UID, that is a symlink, or that does not decode
//! to 32 bytes fails closed immediately.

use crate::ProtectedSecretBackend;
use anyhow::{anyhow, bail, ensure, Result};
use async_trait::async_trait;
use base64::Engine as _;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

pub const DEFAULT_SYSTEM_KEK_PATH: &str = "/etc/zen-agent/secret.kek";
pub const DEFAULT_SYSTEM_SECRETS_PATH: &str = "/var/lib/zen-agent/team/secrets.enc.json";
pub const SYSTEMD_KEK_CREDENTIAL_NAME: &str = "zen-secret-kek";
pub const ENV_SECRET_KEK_PATH: &str = "ZEN_AGENT_SECRET_KEK_PATH";
pub const ENV_SECRETS_FILE: &str = "ZEN_AGENT_SECRETS_FILE";

const STORE_VERSION: u32 = 1;
const DEFAULT_NAMESPACE: &str = "zen-agent.secret.v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretBackendPreflightError {
    KekUnavailable,
    KekInsecureOwner,
    KekInsecurePermissions,
    KekInvalidFormat,
    StoreInsecurePermissions,
    StoreUnwritable,
}

impl SecretBackendPreflightError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::KekUnavailable => "secret_kek_unavailable",
            Self::KekInsecureOwner => "secret_kek_insecure_owner",
            Self::KekInsecurePermissions => "secret_kek_insecure_permissions",
            Self::KekInvalidFormat => "secret_kek_invalid",
            Self::StoreInsecurePermissions => "secret_store_insecure_permissions",
            Self::StoreUnwritable => "secret_store_unwritable",
        }
    }
}

impl fmt::Display for SecretBackendPreflightError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for SecretBackendPreflightError {}

#[derive(Debug, Clone)]
pub struct EncryptedFileSecretConfig {
    pub store_path: PathBuf,
    pub kek_candidates: Vec<PathBuf>,
    pub credentials_directory: Option<PathBuf>,
    pub namespace: String,
    pub strict_explicit_kek: bool,
}

impl EncryptedFileSecretConfig {
    pub fn from_paths(store_path: PathBuf, kek_path: PathBuf) -> Self {
        Self {
            store_path,
            kek_candidates: vec![kek_path],
            credentials_directory: None,
            namespace: DEFAULT_NAMESPACE.to_owned(),
            strict_explicit_kek: true,
        }
    }

    pub fn for_profile_dir(profile_dir: &Path) -> Self {
        let store_path = std::env::var_os(ENV_SECRETS_FILE)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| profile_dir.join("secrets.enc.json"));
        let credentials_directory = std::env::var_os("CREDENTIALS_DIRECTORY")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let explicit_kek = std::env::var_os(ENV_SECRET_KEK_PATH)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let (kek_candidates, strict_explicit_kek) = if let Some(explicit) = explicit_kek {
            (vec![explicit], true)
        } else {
            (
                vec![
                    profile_dir.join("secret.kek"),
                    PathBuf::from(DEFAULT_SYSTEM_KEK_PATH),
                ],
                false,
            )
        };
        Self {
            store_path,
            kek_candidates,
            credentials_directory,
            namespace: DEFAULT_NAMESPACE.to_owned(),
            strict_explicit_kek,
        }
    }
}

#[derive(Clone)]
pub struct EncryptedFileSecretBackend {
    config: Arc<EncryptedFileSecretConfig>,
    lock: Arc<Mutex<()>>,
}

impl fmt::Debug for EncryptedFileSecretBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EncryptedFileSecretBackend")
            .field("store_path", &self.config.store_path)
            .field("namespace", &self.config.namespace)
            .finish()
    }
}

impl EncryptedFileSecretBackend {
    pub fn new(config: EncryptedFileSecretConfig) -> Self {
        Self {
            config: Arc::new(config),
            lock: Arc::new(Mutex::new(())),
        }
    }

    /// Startup check: fails closed immediately if any existing KEK candidate or secret store file
    /// has insecure permissions/ownership/format, or if an explicit KEK env override is missing.
    pub fn validate_existing_if_present(&self) -> Result<()> {
        if let Some(dir) = &self.config.credentials_directory {
            let cred_path = dir.join(SYSTEMD_KEK_CREDENTIAL_NAME);
            if cred_path.exists() {
                let _ = load_kek_from_path(&cred_path, true)?;
                validate_existing_store_file(&self.config.store_path)?;
                return Ok(());
            }
        }
        let mut found_existing = false;
        for candidate in &self.config.kek_candidates {
            if std::fs::symlink_metadata(candidate).is_ok() {
                let _ = load_kek_from_path(candidate, false)?;
                found_existing = true;
                break;
            }
        }
        if self.config.strict_explicit_kek && !found_existing {
            return Err(anyhow!(SecretBackendPreflightError::KekUnavailable));
        }
        validate_existing_store_file(&self.config.store_path)?;
        Ok(())
    }

    /// Deployment preflight check: requires a valid, secure KEK and writable store location.
    pub fn preflight(&self) -> Result<(), SecretBackendPreflightError> {
        let _ = self.resolve_kek()?;
        validate_store_location(&self.config.store_path)
    }

    fn resolve_kek(&self) -> Result<Zeroizing<[u8; 32]>, SecretBackendPreflightError> {
        if let Some(dir) = &self.config.credentials_directory {
            let cred_path = dir.join(SYSTEMD_KEK_CREDENTIAL_NAME);
            if std::fs::symlink_metadata(&cred_path).is_ok() {
                return load_kek_from_path(&cred_path, true);
            }
        }
        for candidate in &self.config.kek_candidates {
            if std::fs::symlink_metadata(candidate).is_ok() {
                return load_kek_from_path(candidate, false);
            }
        }
        Err(SecretBackendPreflightError::KekUnavailable)
    }

    fn aad_bytes(&self, account: &str) -> Vec<u8> {
        format!("{}:{account}", self.config.namespace).into_bytes()
    }

    fn with_locked_store<T>(
        &self,
        action: impl FnOnce(&mut EncryptedStoreFile) -> Result<T>,
    ) -> Result<T> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| anyhow!("secret_backend.lock_poisoned"))?;
        let parent = self
            .config
            .store_path
            .parent()
            .ok_or_else(|| anyhow!("secret_backend.invalid_store_path"))?;
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        let _file_lock = acquire_unix_file_lock(parent, &self.config.store_path)?;

        validate_existing_store_file(&self.config.store_path)?;
        let mut store = read_store_file(&self.config.store_path)?;
        let result = action(&mut store)?;
        Ok(result)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedStoreFile {
    version: u32,
    entries: BTreeMap<String, EncryptedEntry>,
}

impl Default for EncryptedStoreFile {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedEntry {
    nonce_b64: String,
    ciphertext_b64: String,
}

#[async_trait]
impl ProtectedSecretBackend for EncryptedFileSecretBackend {
    async fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        ensure!(
            !account.is_empty() && !account.chars().any(char::is_control),
            "secret_backend.invalid_account"
        );
        let kek = self.resolve_kek().map_err(|e| anyhow!("{e}"))?;
        let aad = self.aad_bytes(account);
        let entry = encrypt_value(&kek, &aad, secret.as_bytes())?;
        let store_path = self.config.store_path.clone();
        self.with_locked_store(|store| {
            store.entries.insert(account.to_owned(), entry);
            write_store_file_atomic(&store_path, store)
        })
    }

    async fn get_secret(&self, account: &str) -> Result<Option<String>> {
        ensure!(
            !account.is_empty() && !account.chars().any(char::is_control),
            "secret_backend.invalid_account"
        );
        let kek = self.resolve_kek().map_err(|e| anyhow!("{e}"))?;
        let aad = self.aad_bytes(account);
        let entry = self.with_locked_store(|store| Ok(store.entries.get(account).cloned()))?;
        let Some(entry) = entry else {
            return Ok(None);
        };
        let plaintext = decrypt_value(&kek, &aad, &entry)?;
        let text = String::from_utf8(plaintext.to_vec())
            .map_err(|_| anyhow!("secret_backend.invalid_utf8"))?;
        Ok(Some(text))
    }

    async fn delete_secret(&self, account: &str) -> Result<()> {
        ensure!(
            !account.is_empty() && !account.chars().any(char::is_control),
            "secret_backend.invalid_account"
        );
        let _kek = self.resolve_kek().map_err(|e| anyhow!("{e}"))?;
        let store_path = self.config.store_path.clone();
        self.with_locked_store(|store| {
            if store.entries.remove(account).is_some() {
                write_store_file_atomic(&store_path, store)?;
            }
            Ok(())
        })
    }
}

fn encrypt_value(kek: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Result<EncryptedEntry> {
    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| anyhow!("secret_backend.rng_failed"))?;
    let unbound =
        UnboundKey::new(&AES_256_GCM, kek).map_err(|_| anyhow!("secret_backend.invalid_kek"))?;
    let key = LessSafeKey::new(unbound);
    let mut in_out = plaintext.to_vec();
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(aad),
        &mut in_out,
    )
    .map_err(|_| anyhow!("secret_backend.encrypt_failed"))?;
    Ok(EncryptedEntry {
        nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce_bytes),
        ciphertext_b64: base64::engine::general_purpose::STANDARD.encode(&in_out),
    })
}

fn decrypt_value(kek: &[u8; 32], aad: &[u8], entry: &EncryptedEntry) -> Result<Zeroizing<Vec<u8>>> {
    let nonce_vec = base64::engine::general_purpose::STANDARD
        .decode(entry.nonce_b64.trim())
        .map_err(|_| anyhow!("secret_backend.corrupt_entry"))?;
    let nonce_bytes: [u8; NONCE_LEN] = nonce_vec
        .try_into()
        .map_err(|_| anyhow!("secret_backend.corrupt_entry"))?;
    let mut ciphertext = base64::engine::general_purpose::STANDARD
        .decode(entry.ciphertext_b64.trim())
        .map_err(|_| anyhow!("secret_backend.corrupt_entry"))?;
    let unbound =
        UnboundKey::new(&AES_256_GCM, kek).map_err(|_| anyhow!("secret_backend.invalid_kek"))?;
    let key = LessSafeKey::new(unbound);
    let plaintext = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(aad),
            &mut ciphertext,
        )
        .map_err(|_| anyhow!("secret_backend.decrypt_failed"))?;
    Ok(Zeroizing::new(plaintext.to_vec()))
}

fn load_kek_from_path(
    path: &Path,
    from_systemd_credentials: bool,
) -> Result<Zeroizing<[u8; 32]>, SecretBackendPreflightError> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|_| SecretBackendPreflightError::KekUnavailable)?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err(SecretBackendPreflightError::KekInsecurePermissions);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let mode = metadata.permissions().mode() & 0o777;
        if !from_systemd_credentials {
            let euid = unsafe { libc::geteuid() };
            if metadata.uid() != euid {
                return Err(SecretBackendPreflightError::KekInsecureOwner);
            }
            if (mode & 0o077) != 0 {
                return Err(SecretBackendPreflightError::KekInsecurePermissions);
            }
        } else if (mode & 0o007) != 0 {
            return Err(SecretBackendPreflightError::KekInsecurePermissions);
        }
    }
    #[cfg(not(unix))]
    let _ = from_systemd_credentials;

    let mut raw = Zeroizing::new(Vec::new());
    let file = File::open(path).map_err(|_| SecretBackendPreflightError::KekUnavailable)?;
    file.take(1024)
        .read_to_end(&mut raw)
        .map_err(|_| SecretBackendPreflightError::KekUnavailable)?;
    parse_kek_material(&raw)
}

fn parse_kek_material(raw: &[u8]) -> Result<Zeroizing<[u8; 32]>, SecretBackendPreflightError> {
    if raw.len() == 32 {
        let mut out = Zeroizing::new([0u8; 32]);
        out.copy_from_slice(raw);
        return Ok(out);
    }
    if let Ok(text) = std::str::from_utf8(raw) {
        let trimmed = text.trim();
        if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            let mut out = Zeroizing::new([0u8; 32]);
            for (index, chunk) in trimmed.as_bytes().chunks_exact(2).enumerate() {
                let hex_pair = std::str::from_utf8(chunk)
                    .map_err(|_| SecretBackendPreflightError::KekInvalidFormat)?;
                out[index] = u8::from_str_radix(hex_pair, 16)
                    .map_err(|_| SecretBackendPreflightError::KekInvalidFormat)?;
            }
            return Ok(out);
        }
        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(trimmed) {
            if decoded.len() == 32 {
                let mut out = Zeroizing::new([0u8; 32]);
                out.copy_from_slice(&decoded);
                return Ok(out);
            }
        }
    }
    Err(SecretBackendPreflightError::KekInvalidFormat)
}

fn validate_existing_store_file(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
                bail!("{}", SecretBackendPreflightError::StoreInsecurePermissions);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if (metadata.permissions().mode() & 0o077) != 0 {
                    bail!("{}", SecretBackendPreflightError::StoreInsecurePermissions);
                }
            }
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn validate_store_location(path: &Path) -> Result<(), SecretBackendPreflightError> {
    if validate_existing_store_file(path).is_err() {
        return Err(SecretBackendPreflightError::StoreInsecurePermissions);
    }
    let Some(parent) = path.parent() else {
        return Err(SecretBackendPreflightError::StoreUnwritable);
    };
    if !parent.is_dir() {
        return Err(SecretBackendPreflightError::StoreUnwritable);
    }
    let probe_name = format!(".zen-secret-probe-{}", uuid::Uuid::new_v4());
    let probe_path = parent.join(probe_name);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&probe_path) {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe_path);
            Ok(())
        }
        Err(_) => Err(SecretBackendPreflightError::StoreUnwritable),
    }
}

fn read_store_file(path: &Path) -> Result<EncryptedStoreFile> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let store: EncryptedStoreFile = serde_json::from_slice(&bytes)
                .map_err(|_| anyhow!("secret_backend.corrupt_store"))?;
            ensure!(
                store.version == STORE_VERSION,
                "secret_backend.unsupported_store_version"
            );
            Ok(store)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(EncryptedStoreFile::default())
        }
        Err(error) => Err(error.into()),
    }
}

fn write_store_file_atomic(path: &Path, store: &EncryptedStoreFile) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("secret_backend.invalid_store_path"))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow!("secret_backend.invalid_store_path"))?;
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));
    let payload = serde_json::to_vec_pretty(store)?;

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp_path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(&payload)?;
    file.sync_all()?;
    drop(file);

    std::fs::rename(&tmp_path, path)?;
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(unix)]
struct UnixFileLock {
    file: File,
}

#[cfg(unix)]
impl Drop for UnixFileLock {
    fn drop(&mut self) {
        use std::os::unix::io::AsRawFd;
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn acquire_unix_file_lock(parent: &Path, store_path: &Path) -> Result<UnixFileLock> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    let name = store_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("secrets.enc.json");
    let lock_path = parent.join(format!(".{name}.lock"));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    ensure!(rc == 0, "secret_backend.lock_failed");
    Ok(UnixFileLock { file })
}
