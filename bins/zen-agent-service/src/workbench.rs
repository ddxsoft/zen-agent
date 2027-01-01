//! Local workbench runtime discovery file (`<profile>/runtime/workbench.json`).

use anyhow::{anyhow, Result};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use zen_agent_http::workbench::providers::{
    redact_provider_base_url, WorkbenchProviderControlError, WorkbenchProviderControlPort,
    WorkbenchProviderModel, WorkbenchProviderModelSwitch, WorkbenchProviderModels,
    WorkbenchProviderProfileDeleteOutcome, WorkbenchProviderProfileSummary,
    WorkbenchProviderProfileSwitch, WorkbenchProviderProfileTestOutcome,
    WorkbenchProviderProfileUpsertOutcome, WorkbenchProviderProfileUpsertRequest,
    WorkbenchProviderProfiles, WorkbenchProviderStatus,
};
use zeroize::Zeroizing;

use crate::grpc::{ProviderControlError, SharedProviderControl, SharedProviderStatusView};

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
    #[serde(skip_serializing_if = "Option::is_none")]
    ui_url: Option<String>,
    static_ui_enabled: bool,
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
    #[cfg(unix)]
    identity: RuntimeFileIdentity,
}

struct PendingTempFile {
    path: PathBuf,
    armed: bool,
}

impl Drop for PendingTempFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl WorkbenchRuntimeGuard {
    pub fn write(
        profile_dir: &Path,
        pid: u32,
        listen_address: SocketAddr,
        allowed_origins: &[String],
        static_ui_enabled: bool,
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
            ui_url: static_ui_enabled.then(|| format!("http://{listen_address}/")),
            static_ui_enabled,
            allowed_origins,
            bootstrap_token: token.as_str(),
            started_at,
        };
        let bytes = Zeroizing::new(serde_json::to_string_pretty(&document)?);
        if bytes.len() as u64 > MAX_RUNTIME_FILE_BYTES {
            return Err(anyhow!("workbench.runtime_file_too_large"));
        }
        let mut temp_nonce = [0u8; 8];
        SystemRandom::new()
            .fill(&mut temp_nonce)
            .map_err(|_| anyhow!("workbench.token_generation_failed"))?;
        let mut nonce_hex = String::with_capacity(16);
        for byte in temp_nonce {
            use std::fmt::Write as _;
            let _ = write!(nonce_hex, "{byte:02x}");
        }
        let temp_path = runtime_dir.join(format!(".workbench.json.tmp.{pid}.{nonce_hex}"));
        reject_symlink_target_or_absent(&temp_path)?;
        #[cfg(unix)]
        let identity = write_private_new_file(&temp_path, bytes.as_bytes())?;
        #[cfg(not(unix))]
        let _ = write_private_new_file(&temp_path, bytes.as_bytes())?;
        let mut temp_guard = PendingTempFile {
            path: temp_path,
            armed: true,
        };
        // std::fs::rename replaces an existing target atomically on both
        // Unix (rename) and Windows (MoveFileExW with REPLACE_EXISTING).
        fs::rename(&temp_guard.path, &path)?;
        temp_guard.armed = false;
        Ok(Self {
            path,
            pid,
            #[cfg(unix)]
            identity,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn cleanup(&self) {
        let Ok(Some((pid, identity))) = read_runtime_pid(&self.path) else {
            return;
        };
        if pid != self.pid {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let Ok(current) = fs::symlink_metadata(&self.path) else {
                return;
            };
            if is_link_or_reparse(&current)
                || !current.is_file()
                || current.dev() != self.identity.dev
                || current.ino() != self.identity.ino
                || current.dev() != identity.dev
                || current.ino() != identity.ino
            {
                return;
            }
        }
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for WorkbenchRuntimeGuard {
    fn drop(&mut self) {
        self.cleanup();
    }
}

#[cfg(unix)]
struct RuntimeFileIdentity {
    dev: u64,
    ino: u64,
}

#[cfg(not(unix))]
struct RuntimeFileIdentity;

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
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
        if let Some(parent) = runtime_dir.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(runtime_dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(runtime_dir)?;
        let meta = dir.metadata()?;
        if !meta.is_dir() {
            return Err(anyhow!("workbench.runtime_dir_invalid"));
        }
        dir.set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(runtime_dir)?;
        let meta = fs::symlink_metadata(runtime_dir)?;
        if is_link_or_reparse(&meta) || !meta.is_dir() {
            return Err(anyhow!("workbench.runtime_dir_symlink_rejected"));
        }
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

fn write_private_new_file(path: &Path, bytes: &[u8]) -> Result<RuntimeFileIdentity> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        let meta = file.metadata()?;
        RuntimeFileIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        }
    };
    #[cfg(not(unix))]
    let identity = RuntimeFileIdentity;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = result {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(identity)
}

fn read_runtime_pid(path: &Path) -> Result<Option<(u32, RuntimeFileIdentity)>> {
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
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        RuntimeFileIdentity {
            dev: opened.dev(),
            ino: opened.ino(),
        }
    };
    #[cfg(not(unix))]
    let identity = RuntimeFileIdentity;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_RUNTIME_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RUNTIME_FILE_BYTES {
        return Err(anyhow!("workbench.runtime_file_too_large"));
    }
    let document: WorkbenchRuntimePidDocument = serde_json::from_slice(&bytes)?;
    Ok(Some((document.pid, identity)))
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
        let guard = WorkbenchRuntimeGuard::write(&profile, 4242, listen, &origins, true, &token)?;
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
        assert_eq!(document["ui_url"], "http://127.0.0.1:54321/");
        assert_eq!(document["static_ui_enabled"], true);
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
            let dir_mode = std::fs::metadata(profile.join("runtime"))?
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "runtime dir must be 0700");
        }
        guard.cleanup();
        assert!(!path.exists(), "cleanup must remove matching-pid file");
        Ok(())
    }

    #[test]
    fn bootstrap_token_debug_is_redacted() {
        let token = WorkbenchBootstrapToken::generate().expect("token");
        let rendered = format!("{token:?}");
        assert!(rendered.contains("redacted"));
        assert!(!rendered.contains(token.as_str()));
    }

    #[test]
    fn runtime_file_rejects_oversized_document_and_leaves_no_temp_file() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("profile");
        std::fs::create_dir_all(&profile)?;
        let token = WorkbenchBootstrapToken::generate()?;
        let listen: std::net::SocketAddr = "127.0.0.1:54324".parse()?;
        let origins = vec!["a".repeat(17 * 1024)];
        let error = WorkbenchRuntimeGuard::write(&profile, 7, listen, &origins, false, &token)
            .err()
            .expect("oversized runtime document must fail");
        assert!(error
            .to_string()
            .contains("workbench.runtime_file_too_large"));
        let runtime = profile.join("runtime");
        assert_eq!(std::fs::read_dir(&runtime)?.count(), 0);
        Ok(())
    }

    #[test]
    fn runtime_file_cleanup_preserves_malformed_file() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("profile");
        std::fs::create_dir_all(&profile)?;
        let token = WorkbenchBootstrapToken::generate()?;
        let listen: std::net::SocketAddr = "127.0.0.1:54325".parse()?;
        let guard = WorkbenchRuntimeGuard::write(&profile, 333, listen, &[], false, &token)?;
        let path = profile.join("runtime").join("workbench.json");
        std::fs::write(&path, "{not valid json")?;
        guard.cleanup();
        assert!(path.exists());
        Ok(())
    }

    #[test]
    fn runtime_file_cleanup_preserves_newer_pid_file() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("profile");
        std::fs::create_dir_all(&profile)?;
        let token = WorkbenchBootstrapToken::generate()?;
        let listen: std::net::SocketAddr = "127.0.0.1:54322".parse()?;
        let guard = WorkbenchRuntimeGuard::write(&profile, 111, listen, &[], false, &token)?;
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
        assert!(
            WorkbenchRuntimeGuard::write(&profile_link, 1, listen, &[], false, &token).is_err()
        );

        let profile_target = temp.path().join("profile-target");
        std::fs::create_dir_all(profile_target.join("runtime"))?;
        let target = outside.join("target.json");
        std::fs::write(&target, "original")?;
        symlink(
            &target,
            profile_target.join("runtime").join("workbench.json"),
        )?;
        assert!(
            WorkbenchRuntimeGuard::write(&profile_target, 2, listen, &[], false, &token).is_err()
        );
        assert_eq!(std::fs::read_to_string(&target)?, "original");
        Ok(())
    }
}

pub struct ServiceWorkbenchProviderControl {
    control: SharedProviderControl,
}

impl ServiceWorkbenchProviderControl {
    pub(crate) fn new(control: SharedProviderControl) -> Self {
        Self { control }
    }

    fn ensure_personal(&self) -> Result<(), WorkbenchProviderControlError> {
        if self.control.team_enforced() {
            Err(WorkbenchProviderControlError::Forbidden)
        } else {
            Ok(())
        }
    }

    fn map_error(error: ProviderControlError) -> WorkbenchProviderControlError {
        match error {
            ProviderControlError::InvalidInput(_) | ProviderControlError::Build(_) => {
                WorkbenchProviderControlError::InvalidInput
            }
            ProviderControlError::NotFound(_) => WorkbenchProviderControlError::NotFound,
            ProviderControlError::Conflict(message) => {
                WorkbenchProviderControlError::Conflict(message)
            }
            ProviderControlError::Internal(_) => WorkbenchProviderControlError::Unavailable,
        }
    }

    fn model_dto(entry: zen_agent_domain::ProviderModelDescriptor) -> WorkbenchProviderModel {
        WorkbenchProviderModel {
            model: entry.model,
            display_name: entry.display_name,
            max_context_units: entry.max_context_units,
            supports_tools: entry.supports_tools,
            supports_streaming: entry.supports_streaming,
        }
    }

    fn profile_summary_dto(
        profile: crate::grpc::SharedProviderProfileView,
    ) -> WorkbenchProviderProfileSummary {
        WorkbenchProviderProfileSummary {
            profile_name: profile.profile_name,
            provider: profile.provider,
            active_model: profile.active_model,
            base_url_redacted: redact_provider_base_url(profile.base_url.as_deref()),
            model_count: profile.model_count,
            latest_check_status: profile.latest_check_status,
            revision: profile.revision,
            api_format: profile.api_format,
            default_model: profile.default_model,
            api_key_env: profile.api_key_env,
            has_secret: profile.secret_hint.is_some(),
            secret_hint: profile.secret_hint,
            api_version: profile.api_version,
            models: profile.models.into_iter().map(Self::model_dto).collect(),
        }
    }

    fn status_dto(view: SharedProviderStatusView) -> WorkbenchProviderStatus {
        WorkbenchProviderStatus {
            provider: view.provider,
            active_model: view.active_model,
            active_profile_name: view.active_profile_name,
            base_url_redacted: redact_provider_base_url(view.base_url.as_deref()),
            runtime_implementation: view.runtime_implementation,
            configured_model_count: view.configured_model_count,
            latest_check_status: view.latest_check_status,
        }
    }
}

#[axum::async_trait]
impl WorkbenchProviderControlPort for ServiceWorkbenchProviderControl {
    async fn get_provider_status(
        &self,
    ) -> Result<WorkbenchProviderStatus, WorkbenchProviderControlError> {
        self.ensure_personal()?;
        let view = self
            .control
            .provider_status_view()
            .await
            .map_err(Self::map_error)?;
        Ok(Self::status_dto(view))
    }

    async fn list_models(&self) -> Result<WorkbenchProviderModels, WorkbenchProviderControlError> {
        self.ensure_personal()?;
        let view = self.control.list_models().await.map_err(Self::map_error)?;
        Ok(WorkbenchProviderModels {
            active_model: view.active_model,
            models: view
                .models
                .into_iter()
                .map(|entry| WorkbenchProviderModel {
                    model: entry.model,
                    display_name: entry.display_name,
                    max_context_units: entry.max_context_units,
                    supports_tools: entry.supports_tools,
                    supports_streaming: entry.supports_streaming,
                })
                .collect(),
        })
    }

    async fn switch_model(
        &self,
        model: &str,
    ) -> Result<WorkbenchProviderModelSwitch, WorkbenchProviderControlError> {
        self.ensure_personal()?;
        let outcome = self
            .control
            .switch_model(model)
            .await
            .map_err(Self::map_error)?;
        Ok(WorkbenchProviderModelSwitch {
            previous_model: outcome.previous_model,
            status: Self::status_dto(outcome.status),
        })
    }

    async fn list_provider_profiles(
        &self,
    ) -> Result<WorkbenchProviderProfiles, WorkbenchProviderControlError> {
        self.ensure_personal()?;
        let view = self
            .control
            .list_provider_profiles()
            .await
            .map_err(Self::map_error)?;
        Ok(WorkbenchProviderProfiles {
            active_profile_name: view.active_profile_name,
            profiles: view
                .profiles
                .into_iter()
                .map(Self::profile_summary_dto)
                .collect(),
        })
    }

    async fn switch_provider_profile(
        &self,
        profile_name: &str,
    ) -> Result<WorkbenchProviderProfileSwitch, WorkbenchProviderControlError> {
        self.ensure_personal()?;
        let outcome = self
            .control
            .switch_provider_profile(profile_name)
            .await
            .map_err(Self::map_error)?;
        Ok(WorkbenchProviderProfileSwitch {
            previous_profile_name: outcome.previous_profile_name,
            status: Self::status_dto(outcome.status),
        })
    }

    async fn upsert_provider_profile(
        &self,
        profile_name: &str,
        request: WorkbenchProviderProfileUpsertRequest,
    ) -> Result<WorkbenchProviderProfileUpsertOutcome, WorkbenchProviderControlError> {
        self.ensure_personal()?;
        let outcome = self
            .control
            .upsert_provider_profile_workbench(
                profile_name,
                crate::grpc::SharedProviderProfileUpsertInput {
                    expected_revision: request.expected_revision,
                    provider: request.provider,
                    api_format: request.api_format,
                    base_url: request.base_url,
                    api_version: request.api_version,
                    api_key_env: request.api_key_env,
                    api_key: request.api_key,
                    clear_secret: request.clear_secret,
                    default_model: request.default_model,
                    active_model: request.active_model,
                    models: request
                        .models
                        .into_iter()
                        .map(|m| {
                            zen_agent_domain::ProviderModelDescriptor::new(
                                m.model,
                                m.display_name,
                                m.max_context_units,
                                m.supports_tools,
                                m.supports_streaming,
                            )
                        })
                        .collect(),
                },
            )
            .await
            .map_err(Self::map_error)?;
        Ok(WorkbenchProviderProfileUpsertOutcome {
            profile: Self::profile_summary_dto(outcome.profile),
            status: Self::status_dto(outcome.status),
            hot_reloaded: outcome.hot_reloaded,
        })
    }

    async fn delete_provider_profile(
        &self,
        profile_name: &str,
        expected_revision: u64,
    ) -> Result<WorkbenchProviderProfileDeleteOutcome, WorkbenchProviderControlError> {
        self.ensure_personal()?;
        let outcome = self
            .control
            .delete_provider_profile_workbench(profile_name, expected_revision)
            .await
            .map_err(Self::map_error)?;
        Ok(WorkbenchProviderProfileDeleteOutcome {
            deleted_profile_name: outcome.deleted_profile_name,
            active_profile_name: outcome.active_profile_name,
        })
    }

    async fn test_provider_profile(
        &self,
        profile_name: &str,
    ) -> Result<WorkbenchProviderProfileTestOutcome, WorkbenchProviderControlError> {
        self.ensure_personal()?;
        let outcome = self
            .control
            .test_provider_profile_workbench(profile_name)
            .await
            .map_err(Self::map_error)?;
        Ok(WorkbenchProviderProfileTestOutcome {
            ok: outcome.ok,
            status: outcome.status,
            reason_code: outcome.reason_code,
            message: outcome.message,
            checked_at: outcome.checked_at,
            latency_ms: outcome.latency_ms,
            latest_check_status: outcome.latest_check_status,
        })
    }
}

#[cfg(test)]
mod provider_control_tests {
    use std::sync::Arc;

    use serde_json::json;
    use zen_agent_adapters::{SqliteRuntimeStateStore, StubChatModel};
    use zen_agent_domain::ApprovalTtlPolicy;
    use zen_agent_http::workbench::providers::{
        WorkbenchProviderControlError, WorkbenchProviderControlPort,
    };
    use zen_agent_ports::ProviderProfileStorePort;

    use super::ServiceWorkbenchProviderControl;
    use crate::config::ResolvedChatModelConfig;
    use crate::grpc::{ConfiguredChatModel, SharedProviderControl, SwitchableChatModel};

    fn stub_profile(profile_name: &str, active_model: &str, models: &[&str]) -> serde_json::Value {
        json!({
            "profile_name": profile_name,
            "provider": "stub",
            "api_format": "stub",
            "auth_source": "none",
            "default_model": models[0],
            "active_model": active_model,
            "allowed_models": models
                .iter()
                .map(|model| json!({
                    "model": model,
                    "display_name": model.to_uppercase(),
                    "max_context_units": 8000,
                    "supports_tools": true,
                    "supports_streaming": true
                }))
                .collect::<Vec<_>>(),
            "max_context_units": 8000,
            "auto_compact_threshold": 6000
        })
    }

    async fn shared_control_with_profiles(
        profiles: Vec<serde_json::Value>,
        team_enforced: bool,
    ) -> (
        tempfile::TempDir,
        SharedProviderControl,
        SqliteRuntimeStateStore,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let database = dir.path().join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400).expect("ttl");
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&database, ttl)
            .await
            .expect("runtime store");
        for profile in profiles {
            let profile = crate::grpc::provider_profile_from_json(&profile.to_string())
                .expect("profile json");
            store
                .upsert_provider_profile(profile)
                .await
                .expect("upsert profile");
        }
        let config = ResolvedChatModelConfig::stub_default();
        let provider_state = SwitchableChatModel::new(
            ConfiguredChatModel::Stub(StubChatModel),
            config.provider_status(),
            config.reliability().clone(),
        );
        let control = SharedProviderControl::new(
            Arc::new(tokio::sync::RwLock::new(())),
            provider_state,
            store.clone(),
            team_enforced,
        );
        (dir, control, store)
    }

    #[tokio::test]
    async fn service_provider_control_switches_model_and_profile_sharing_provider_state() {
        let (_dir, control, store) = shared_control_with_profiles(
            vec![
                stub_profile("default", "stub", &["stub", "stub-alt"]),
                stub_profile("backup", "backup-model", &["backup-model"]),
            ],
            false,
        )
        .await;
        let adapter = ServiceWorkbenchProviderControl::new(control.clone());

        let models = adapter.list_models().await.expect("models");
        assert_eq!(models.active_model, "stub");
        assert_eq!(models.models.len(), 2);

        let switched = adapter
            .switch_model("stub-alt")
            .await
            .expect("switch model");
        assert_eq!(switched.previous_model, "stub");
        assert_eq!(switched.status.active_model, "stub-alt");
        assert_eq!(
            store
                .get_active_provider_profile()
                .await
                .expect("active profile")
                .expect("profile")
                .active_model,
            "stub-alt"
        );
        let grpc_status = control.status_snapshot().await.expect("grpc status");
        assert_eq!(grpc_status.active_model, "stub-alt");
        assert_eq!(
            control
                .provider_status_view()
                .await
                .expect("provider status view")
                .active_model,
            "stub-alt"
        );

        let profiles = adapter.list_provider_profiles().await.expect("profiles");
        assert_eq!(profiles.active_profile_name.as_deref(), Some("default"));
        assert_eq!(profiles.profiles.len(), 2);

        let switched_profile = adapter
            .switch_provider_profile("backup")
            .await
            .expect("switch profile");
        assert_eq!(
            switched_profile.previous_profile_name.as_deref(),
            Some("default")
        );
        assert_eq!(
            switched_profile.status.active_profile_name.as_deref(),
            Some("backup")
        );
        assert_eq!(switched_profile.status.active_model, "backup-model");
        assert_eq!(
            store
                .get_active_provider_profile()
                .await
                .expect("active profile")
                .expect("profile")
                .profile_name
                .as_str(),
            "backup"
        );
        assert_eq!(
            control
                .status_snapshot()
                .await
                .expect("grpc status")
                .active_model,
            "backup-model"
        );
    }

    #[tokio::test]
    async fn service_provider_control_serializes_concurrent_switches() {
        let (_dir, control, _store) = shared_control_with_profiles(
            vec![stub_profile("default", "stub", &["stub", "stub-alt"])],
            false,
        )
        .await;
        let adapter = ServiceWorkbenchProviderControl::new(control.clone());
        let (first, second) = tokio::join!(
            adapter.switch_model("stub-alt"),
            control.switch_model("stub")
        );
        let mut previous = vec![
            first.expect("workbench switch").previous_model,
            second.expect("grpc switch").previous_model,
        ];
        previous.sort();
        assert_eq!(
            previous,
            vec!["stub".to_owned(), "stub-alt".to_owned()],
            "shared switch mutex must serialize workbench and gRPC switches"
        );
    }

    #[tokio::test]
    async fn service_provider_control_does_not_mutate_db_when_model_switch_build_fails() {
        let (_dir, control, store) = shared_control_with_profiles(
            vec![json!({
                "profile_name": "remote",
                "provider": "openai-compatible",
                "api_format": "openai_compatible",
                "auth_source": "credential_ref",
                "credential_ref": "ZEN_AGENT_TEST_MISSING_PROVIDER_KEY_313_B",
                "base_url": "https://api.example/v1",
                "default_model": "gpt-a",
                "active_model": "gpt-a",
                "allowed_models": [
                    {
                        "model": "gpt-a",
                        "display_name": "GPT A",
                        "max_context_units": 8000,
                        "supports_tools": true,
                        "supports_streaming": true
                    },
                    {
                        "model": "gpt-b",
                        "display_name": "GPT B",
                        "max_context_units": 8000,
                        "supports_tools": true,
                        "supports_streaming": true
                    }
                ],
                "max_context_units": 8000,
                "auto_compact_threshold": 6000
            })],
            false,
        )
        .await;
        let adapter = ServiceWorkbenchProviderControl::new(control.clone());
        let before = control.provider_status_view().await.expect("status before");

        let error = adapter
            .switch_model("gpt-b")
            .await
            .expect_err("missing api key must fail model build");
        assert!(matches!(error, WorkbenchProviderControlError::InvalidInput));
        let active = store
            .get_active_provider_profile()
            .await
            .expect("active profile")
            .expect("profile");
        assert_eq!(active.active_model, "gpt-a");
        let after = control.provider_status_view().await.expect("status after");
        assert_eq!(after.active_model, before.active_model);
        assert_eq!(after.active_model, "gpt-a");
    }

    #[tokio::test]
    async fn service_provider_control_does_not_mutate_db_when_model_build_fails() {
        let missing_env = "ZEN_AGENT_TEST_MISSING_PROVIDER_KEY_313";
        assert!(std::env::var(missing_env).is_err());
        let (_dir, control, store) = shared_control_with_profiles(
            vec![
                stub_profile("default", "stub", &["stub", "stub-alt"]),
                json!({
                    "profile_name": "broken",
                    "provider": "openai-compatible",
                    "api_format": "openai_compatible",
                    "auth_source": "credential_ref",
                    "credential_ref": missing_env,
                    "base_url": "https://api.example/v1",
                    "default_model": "gpt-x",
                    "active_model": "gpt-x",
                    "allowed_models": [{
                        "model": "gpt-x",
                        "display_name": "GPT X",
                        "max_context_units": 8000,
                        "supports_tools": true,
                        "supports_streaming": true
                    }],
                    "max_context_units": 8000,
                    "auto_compact_threshold": 6000
                }),
            ],
            false,
        )
        .await;
        let adapter = ServiceWorkbenchProviderControl::new(control.clone());
        let before = control.provider_status_view().await.expect("status before");

        let error = adapter
            .switch_provider_profile("broken")
            .await
            .expect_err("missing api key must fail model build");
        assert!(matches!(error, WorkbenchProviderControlError::InvalidInput));
        let active = store
            .get_active_provider_profile()
            .await
            .expect("active profile")
            .expect("profile");
        assert_eq!(active.profile_name.as_str(), "default");
        let after = control.provider_status_view().await.expect("status after");
        assert_eq!(after.active_model, before.active_model);
        assert_eq!(after.active_profile_name.as_deref(), Some("default"));

        let error = adapter
            .switch_model("not-a-model")
            .await
            .expect_err("unknown model must be rejected");
        assert!(matches!(error, WorkbenchProviderControlError::InvalidInput));
        assert_eq!(
            store
                .get_active_provider_profile()
                .await
                .expect("active profile")
                .expect("profile")
                .active_model,
            "stub"
        );
    }

    #[tokio::test]
    async fn service_provider_control_redacts_url_userinfo_and_never_exposes_api_key() {
        let (_dir, control, _store) = shared_control_with_profiles(
            vec![json!({
                "profile_name": "remote",
                "provider": "openai-compatible",
                "api_format": "openai_compatible",
                "auth_source": "credential_ref",
                "credential_ref": "provider.test.redaction.key",
                "base_url": "https://user:secret@api.example/v1?api_key=sk-123",
                "default_model": "gpt-x",
                "active_model": "gpt-x",
                "allowed_models": [{
                    "model": "gpt-x",
                    "display_name": "GPT X",
                    "max_context_units": 8000,
                    "supports_tools": true,
                    "supports_streaming": true
                }],
                "max_context_units": 8000,
                "auto_compact_threshold": 6000
            })],
            false,
        )
        .await;
        let adapter = ServiceWorkbenchProviderControl::new(control);

        let status = adapter
            .get_provider_status()
            .await
            .expect("provider status");
        assert_eq!(
            status.base_url_redacted.as_deref(),
            Some("https://api.example/v1")
        );
        let serialized = serde_json::to_string(&status).expect("serialize");
        for forbidden in ["user", "secret", "sk-123", "api_key"] {
            assert!(!serialized.contains(forbidden), "{forbidden}: {serialized}");
        }

        let profiles = adapter
            .list_provider_profiles()
            .await
            .expect("provider profiles");
        assert_eq!(
            profiles.profiles[0].base_url_redacted.as_deref(),
            Some("https://api.example/v1")
        );
        assert!(!profiles.profiles[0].has_secret);
        assert!(profiles.profiles[0].secret_hint.is_none());
        let serialized = serde_json::to_string(&profiles).expect("serialize");
        for forbidden in ["user:secret", "user", "sk-123", "?api_key=", "\"api_key\":"] {
            assert!(!serialized.contains(forbidden), "{forbidden}: {serialized}");
        }
    }

    #[tokio::test]
    async fn service_provider_control_rejects_team_enforced() {
        let (_dir, control, _store) =
            shared_control_with_profiles(vec![stub_profile("default", "stub", &["stub"])], true)
                .await;
        let adapter = ServiceWorkbenchProviderControl::new(control);
        let error = adapter
            .get_provider_status()
            .await
            .expect_err("team enforced must fail closed");
        assert!(matches!(error, WorkbenchProviderControlError::Forbidden));
    }

    #[tokio::test]
    async fn service_provider_control_allows_concurrent_reads_and_maps_db_failure_to_unavailable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let database = dir.path().join("provider-db-err.sqlite3");
        let database_url = format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"));
        let store = SqliteRuntimeStateStore::connect(&database_url)
            .await
            .expect("runtime store");
        for profile in [
            stub_profile("default", "stub", &["stub", "stub-alt"]),
            stub_profile("backup", "backup-model", &["backup-model"]),
        ] {
            let profile = crate::grpc::provider_profile_from_json(&profile.to_string())
                .expect("profile json");
            store
                .upsert_provider_profile(profile)
                .await
                .expect("upsert profile");
        }
        let config = ResolvedChatModelConfig::stub_default();
        let provider_state = SwitchableChatModel::new(
            ConfiguredChatModel::Stub(StubChatModel),
            config.provider_status(),
            config.reliability().clone(),
        );
        let control = SharedProviderControl::new(
            Arc::new(tokio::sync::RwLock::new(())),
            provider_state,
            store.clone(),
            false,
        );
        let adapter = ServiceWorkbenchProviderControl::new(control.clone());

        let (status, models, profiles) = tokio::join!(
            adapter.get_provider_status(),
            adapter.list_models(),
            adapter.list_provider_profiles(),
        );
        assert_eq!(status.expect("status").active_model, "stub");
        assert_eq!(models.expect("models").models.len(), 2);
        assert_eq!(profiles.expect("profiles").profiles.len(), 2);

        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&database);
        let pool = sqlx::SqlitePool::connect_with(options)
            .await
            .expect("sqlite pool");
        sqlx::query(
            "CREATE TRIGGER fail_provider_update BEFORE UPDATE ON provider_profiles \
             BEGIN SELECT RAISE(ABORT, 'simulated db write failure'); END;",
        )
        .execute(&pool)
        .await
        .expect("create trigger");
        pool.close().await;

        let error = adapter
            .switch_model("stub-alt")
            .await
            .expect_err("db write failure must return error");
        assert_eq!(
            error,
            WorkbenchProviderControlError::Unavailable,
            "db failure must map to Unavailable, not InvalidInput"
        );
        assert_eq!(
            store
                .get_active_provider_profile()
                .await
                .expect("active profile")
                .expect("profile")
                .active_model,
            "stub"
        );
        assert_eq!(
            control
                .provider_status_view()
                .await
                .expect("memory status")
                .active_model,
            "stub"
        );
    }

    #[tokio::test]
    async fn provider_profile_batch1_crud_test_hot_reload_and_secret_redaction() {
        use zen_agent_adapters::ProtectedSecretBackend;
        use zen_agent_http::workbench::providers::{
            WorkbenchProviderModel, WorkbenchProviderProfileUpsertRequest,
        };

        let (_dir, control, store) =
            shared_control_with_profiles(vec![stub_profile("default", "stub", &["stub"])], false)
                .await;
        let secrets = Arc::new(zen_agent_adapters::InMemoryProtectedSecretBackend::default());
        let control = control.with_secret_backend(secrets.clone());
        let adapter = ServiceWorkbenchProviderControl::new(control.clone());

        let raw_secret = "sk-batch1-very-secret-key-9876";
        let created = adapter
            .upsert_provider_profile(
                "custom-openai",
                WorkbenchProviderProfileUpsertRequest {
                    expected_revision: Some(0),
                    provider: "openai_compatible".to_owned(),
                    api_format: Some("openai_compatible".to_owned()),
                    base_url: Some("https://api.openai.com/v1".to_owned()),
                    api_version: None,
                    api_key_env: None,
                    api_key: Some(raw_secret.to_owned()),
                    clear_secret: false,
                    default_model: "gpt-4.1".to_owned(),
                    active_model: Some("gpt-4.1".to_owned()),
                    models: vec![WorkbenchProviderModel {
                        model: "gpt-4.1".to_owned(),
                        display_name: "GPT-4.1".to_owned(),
                        max_context_units: Some(128_000),
                        supports_tools: true,
                        supports_streaming: true,
                    }],
                },
            )
            .await
            .expect("create profile");
        assert_eq!(created.profile.revision, 1);
        assert!(created.profile.has_secret);
        assert_eq!(created.profile.secret_hint.as_deref(), Some("sk-...9876"));
        assert!(
            !created.hot_reloaded,
            "non-active profile should not hot-reload active model"
        );
        let created_json = serde_json::to_string(&created).expect("serialize");
        assert!(!created_json.contains(raw_secret));
        let account = crate::workbench_zenkb::provider_secret_account("custom-openai");
        assert_eq!(
            secrets.get_secret(&account).await.unwrap().as_deref(),
            Some(raw_secret)
        );

        // Stale revision returns Conflict.
        let conflict = adapter
            .upsert_provider_profile(
                "custom-openai",
                WorkbenchProviderProfileUpsertRequest {
                    expected_revision: Some(0),
                    provider: "openai_compatible".to_owned(),
                    api_format: Some("openai_compatible".to_owned()),
                    base_url: Some("https://api.openai.com/v1".to_owned()),
                    api_version: None,
                    api_key_env: None,
                    api_key: None,
                    clear_secret: false,
                    default_model: "gpt-4.1".to_owned(),
                    active_model: Some("gpt-4.1".to_owned()),
                    models: vec![WorkbenchProviderModel {
                        model: "gpt-4.1".to_owned(),
                        display_name: "GPT-4.1".to_owned(),
                        max_context_units: Some(128_000),
                        supports_tools: true,
                        supports_streaming: true,
                    }],
                },
            )
            .await
            .expect_err("stale revision must conflict");
        assert!(matches!(
            conflict,
            WorkbenchProviderControlError::Conflict(_)
        ));

        // Update active stub profile hot-reloads and clears secret.
        let updated_default = adapter
            .upsert_provider_profile(
                "default",
                WorkbenchProviderProfileUpsertRequest {
                    expected_revision: Some(1),
                    provider: "stub".to_owned(),
                    api_format: Some("stub".to_owned()),
                    base_url: None,
                    api_version: None,
                    api_key_env: None,
                    api_key: Some("sk-temp-stub-secret".to_owned()),
                    clear_secret: false,
                    default_model: "stub-v2".to_owned(),
                    active_model: Some("stub-v2".to_owned()),
                    models: vec![WorkbenchProviderModel {
                        model: "stub-v2".to_owned(),
                        display_name: "Stub V2".to_owned(),
                        max_context_units: Some(8000),
                        supports_tools: true,
                        supports_streaming: true,
                    }],
                },
            )
            .await
            .expect("update active profile");
        assert_eq!(updated_default.profile.revision, 2);
        assert!(updated_default.hot_reloaded);
        assert_eq!(updated_default.status.active_model, "stub-v2");
        assert!(updated_default.profile.has_secret);

        let cleared_default = adapter
            .upsert_provider_profile(
                "default",
                WorkbenchProviderProfileUpsertRequest {
                    expected_revision: Some(2),
                    provider: "stub".to_owned(),
                    api_format: Some("stub".to_owned()),
                    base_url: None,
                    api_version: None,
                    api_key_env: None,
                    api_key: None,
                    clear_secret: true,
                    default_model: "stub-v2".to_owned(),
                    active_model: Some("stub-v2".to_owned()),
                    models: vec![WorkbenchProviderModel {
                        model: "stub-v2".to_owned(),
                        display_name: "Stub V2".to_owned(),
                        max_context_units: Some(8000),
                        supports_tools: true,
                        supports_streaming: true,
                    }],
                },
            )
            .await
            .expect("clear secret");
        assert_eq!(cleared_default.profile.revision, 3);
        assert!(!cleared_default.profile.has_secret);
        assert!(cleared_default.profile.secret_hint.is_none());

        // Test endpoint updates check status.
        let checked = adapter
            .test_provider_profile("default")
            .await
            .expect("test stub profile");
        assert!(checked.ok);
        assert_eq!(checked.latest_check_status, "ready");
        let list = adapter.list_provider_profiles().await.expect("list");
        let def = list
            .profiles
            .iter()
            .find(|p| p.profile_name == "default")
            .expect("default profile");
        assert_eq!(def.latest_check_status.as_deref(), Some("ready"));

        // Deleting active profile returns Conflict.
        let active_del = adapter
            .delete_provider_profile("default", 3)
            .await
            .expect_err("cannot delete active");
        assert!(matches!(
            active_del,
            WorkbenchProviderControlError::Conflict(_)
        ));

        // Deleting non-active profile with wrong revision returns Conflict.
        let bad_del = adapter
            .delete_provider_profile("custom-openai", 99)
            .await
            .expect_err("wrong rev must conflict");
        assert!(matches!(
            bad_del,
            WorkbenchProviderControlError::Conflict(_)
        ));

        // Deleting non-active profile removes DB row and secret.
        let deleted = adapter
            .delete_provider_profile("custom-openai", 1)
            .await
            .expect("delete custom-openai");
        assert_eq!(deleted.deleted_profile_name, "custom-openai");
        assert!(secrets.get_secret(&account).await.unwrap().is_none());
        assert!(store
            .get_provider_profile_with_meta(
                &zen_agent_domain::ProviderProfileName::new("custom-openai").unwrap()
            )
            .await
            .unwrap()
            .is_none());
    }
}
