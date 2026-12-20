//! Local workbench runtime discovery file (`<profile>/runtime/workbench.json`).

use anyhow::{anyhow, Result};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub const WORKBENCH_RUNTIME_SCHEMA_VERSION: &str = "zen.workbench.runtime/v1";
const RUNTIME_DIR_NAME: &str = "runtime";
const RUNTIME_FILE_NAME: &str = "workbench.json";
const MAX_RUNTIME_FILE_BYTES: u64 = 16 * 1024;

pub struct WorkbenchBootstrapToken(Zeroizing<String>);

impl WorkbenchBootstrapToken {
    pub fn generate() -> Result<Self> {
        let rng = SystemRandom::new();
        let mut bytes = Zeroizing::new([0u8; 32]);
        rng.fill(&mut *bytes)
            .map_err(|_| anyhow!("workbench.token_generation_failed"))?;
        let mut hex = String::with_capacity(64);
        for byte in bytes.iter() {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
        }
        Ok(Self(Zeroizing::new(hex)))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for WorkbenchBootstrapToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("WorkbenchBootstrapToken(<redacted>)")
    }
}

#[derive(Serialize)]
struct WorkbenchRuntimeDocument<'a> {
    schema_version: &'static str,
    pid: u32,
    listen_address: String,
    base_url: String,
    allowed_origins: &'a [String],
    bootstrap_token: &'a str,
    started_at: String,
}

#[derive(Deserialize)]
struct WorkbenchRuntimePidDocument {
    pid: u32,
}

pub struct WorkbenchRuntimeGuard {
    path: PathBuf,
    pid: u32,
}

impl WorkbenchRuntimeGuard {
    pub fn write(
        profile_dir: &Path,
        pid: u32,
        listen_address: SocketAddr,
        allowed_origins: &[String],
        token: &WorkbenchBootstrapToken,
    ) -> Result<Self> {
        let runtime_dir = profile_dir.join(RUNTIME_DIR_NAME);
        prepare_runtime_dir(&runtime_dir)?;
        let path = runtime_dir.join(RUNTIME_FILE_NAME);
        reject_symlink_target(&path)?;
        let started_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?;
        let document = WorkbenchRuntimeDocument {
            schema_version: WORKBENCH_RUNTIME_SCHEMA_VERSION,
            pid,
            listen_address: listen_address.to_string(),
            base_url: format!("http://{listen_address}/api/workbench/v1"),
            allowed_origins,
            bootstrap_token: token.as_str(),
            started_at,
        };
        let bytes = serde_json::to_vec_pretty(&document)?;
        let temp_path = runtime_dir.join(format!(".workbench.json.tmp.{pid}"));
        reject_symlink_target_or_absent(&temp_path)?;
        write_private_new_file(&temp_path, &bytes)?;
        #[cfg(windows)]
        if path.exists() {
            fs::remove_file(&path)?;
        }
        fs::rename(&temp_path, &path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        Ok(Self { path, pid })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn cleanup(&self) {
        if matches!(read_runtime_pid(&self.path), Ok(Some(pid)) if pid == self.pid) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Drop for WorkbenchRuntimeGuard {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn is_link_or_reparse(meta: &fs::Metadata) -> bool {
    zen_agent_adapters::is_symlink_or_reparse_metadata(meta)
}

fn prepare_runtime_dir(runtime_dir: &Path) -> Result<()> {
    match fs::symlink_metadata(runtime_dir) {
        Ok(meta) => {
            if is_link_or_reparse(&meta) {
                return Err(anyhow!("workbench.runtime_dir_symlink_rejected"));
            }
            if !meta.is_dir() {
                return Err(anyhow!("workbench.runtime_dir_invalid"));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fs::create_dir_all(runtime_dir)?;
    let meta = fs::symlink_metadata(runtime_dir)?;
    if is_link_or_reparse(&meta) || !meta.is_dir() {
        return Err(anyhow!("workbench.runtime_dir_symlink_rejected"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(runtime_dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn reject_symlink_target(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if is_link_or_reparse(&meta) {
                return Err(anyhow!("workbench.runtime_file_symlink_rejected"));
            }
            if !meta.is_file() {
                return Err(anyhow!("workbench.runtime_file_invalid"));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn reject_symlink_target_or_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if is_link_or_reparse(&meta) {
                return Err(anyhow!("workbench.runtime_file_symlink_rejected"));
            }
            if !meta.is_file() {
                return Err(anyhow!("workbench.runtime_file_invalid"));
            }
            fs::remove_file(path)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn write_private_new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn read_runtime_pid(path: &Path) -> Result<Option<u32>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if is_link_or_reparse(&meta) || !meta.is_file() || meta.len() > MAX_RUNTIME_FILE_BYTES {
        return Err(anyhow!("workbench.runtime_file_invalid"));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    if is_link_or_reparse(&opened) || !opened.is_file() || opened.len() > MAX_RUNTIME_FILE_BYTES {
        return Err(anyhow!("workbench.runtime_file_invalid"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_RUNTIME_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RUNTIME_FILE_BYTES {
        return Err(anyhow!("workbench.runtime_file_too_large"));
    }
    let document: WorkbenchRuntimePidDocument = serde_json::from_slice(&bytes)?;
    Ok(Some(document.pid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn bootstrap_token_is_64_hex_chars_and_unique() {
        let first = WorkbenchBootstrapToken::generate().expect("first token");
        let second = WorkbenchBootstrapToken::generate().expect("second token");
        for token in [&first, &second] {
            assert_eq!(token.as_str().len(), 64);
            assert!(token
                .as_str()
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));
        }
        assert_ne!(first.as_str(), second.as_str());
    }

    #[test]
    fn runtime_file_writes_atomically_and_cleans_up_matching_pid() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("profile");
        std::fs::create_dir_all(&profile)?;
        let token = WorkbenchBootstrapToken::generate()?;
        let listen: std::net::SocketAddr = "127.0.0.1:54321".parse()?;
        let origins = vec![
            "http://127.0.0.1:5173".to_owned(),
            "tauri://localhost".to_owned(),
        ];
        let guard =
            WorkbenchRuntimeGuard::write(&profile, 4242, listen, &origins, &token)?;
        let path = profile.join("runtime").join("workbench.json");
        assert_eq!(guard.path(), path);
        let document: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        assert_eq!(document["schema_version"], "zen.workbench.runtime/v1");
        assert_eq!(document["pid"], 4242);
        assert_eq!(document["listen_address"], "127.0.0.1:54321");
        assert_eq!(
            document["base_url"],
            "http://127.0.0.1:54321/api/workbench/v1"
        );
        assert_eq!(
            document["allowed_origins"],
            serde_json::json!(["http://127.0.0.1:5173", "tauri://localhost"])
        );
        assert_eq!(document["bootstrap_token"], token.as_str());
        assert!(document["started_at"]
            .as_str()
            .is_some_and(|value| !value.is_empty()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "runtime file must be 0600");
        }
        guard.cleanup();
        assert!(!path.exists(), "cleanup must remove matching-pid file");
        Ok(())
    }

    #[test]
    fn runtime_file_cleanup_preserves_newer_pid_file() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("profile");
        std::fs::create_dir_all(&profile)?;
        let token = WorkbenchBootstrapToken::generate()?;
        let listen: std::net::SocketAddr = "127.0.0.1:54322".parse()?;
        let guard = WorkbenchRuntimeGuard::write(&profile, 111, listen, &[], &token)?;
        let path = profile.join("runtime").join("workbench.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "schema_version": "zen.workbench.runtime/v1",
                "pid": 222,
                "listen_address": "127.0.0.1:54322",
                "base_url": "http://127.0.0.1:54322/api/workbench/v1",
                "allowed_origins": [],
                "bootstrap_token": "00",
                "started_at": "2026-12-20T11:00:00Z"
            })
            .to_string(),
        )?;
        guard.cleanup();
        assert!(path.exists(), "old instance must not delete newer pid file");
        let document: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        assert_eq!(document["pid"], 222);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn runtime_file_rejects_symlink_runtime_dir_or_target() -> anyhow::Result<()> {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir()?;
        let token = WorkbenchBootstrapToken::generate()?;
        let listen: std::net::SocketAddr = "127.0.0.1:54323".parse()?;

        let profile_link = temp.path().join("profile-link");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&profile_link)?;
        std::fs::create_dir_all(&outside)?;
        symlink(&outside, profile_link.join("runtime"))?;
        assert!(WorkbenchRuntimeGuard::write(&profile_link, 1, listen, &[], &token).is_err());

        let profile_target = temp.path().join("profile-target");
        std::fs::create_dir_all(profile_target.join("runtime"))?;
        let target = outside.join("target.json");
        std::fs::write(&target, "original")?;
        symlink(&target, profile_target.join("runtime").join("workbench.json"))?;
        assert!(WorkbenchRuntimeGuard::write(&profile_target, 2, listen, &[], &token).is_err());
        assert_eq!(std::fs::read_to_string(&target)?, "original");
        Ok(())
    }
}
