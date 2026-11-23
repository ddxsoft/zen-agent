use std::{fs, io::Write, path::Path, sync::Arc};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use tokio::time::{timeout_at, Instant};
use zen_agent_domain::{BackendGeneration, SecurityDigest, MAX_STARTUP_RECONCILE_ENTRIES};
use zen_agent_ports::{ApprovalAuthorityStorePort, SandboxRuntimePort, WorkspaceOutputApplyPort};

use super::sandbox_process_bridge::SandboxProcessBridge;
use crate::sandbox_execution::EffectAdmissionGate;

const SERVICE_IDENTITY_FILE: &str = "service-instance-v1.json";
const MAX_SERVICE_IDENTITY_BYTES: u64 = 4096;
const STARTUP_RECOVERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

pub(crate) async fn install_recovered_bridge(
    authority: Arc<dyn ApprovalAuthorityStorePort>,
    runtime: Arc<dyn SandboxRuntimePort>,
    output: Arc<dyn WorkspaceOutputApplyPort>,
) -> Result<Arc<SandboxProcessBridge>> {
    let gate = Arc::new(EffectAdmissionGate::new());
    let bridge =
        Arc::new(SandboxProcessBridge::new(authority, runtime, gate).with_output_broker(output));
    let deadline = Instant::now() + STARTUP_RECOVERY_TIMEOUT;
    let mut pages = 0;
    let mut recovered = 0;
    loop {
        if Instant::now() >= deadline {
            bail!("sandbox startup recovery timed out after {pages} pages ({recovered} recovered)");
        }
        let summary = timeout_at(
            deadline,
            bridge.recover_startup(MAX_STARTUP_RECONCILE_ENTRIES),
        )
        .await
        .with_context(|| {
            format!("sandbox startup recovery timed out after {pages} pages ({recovered} recovered)")
        })?
        .with_context(|| {
            format!("sandbox startup recovery failed after {pages} pages ({recovered} recovered)")
        })?;
        pages += 1;
        recovered += summary.recovered;
        tracing::debug!(
            pages,
            recovered,
            more_work = summary.more_work,
            "sandbox startup recovery progress"
        );
        if summary.breaker_open {
            bail!("sandbox startup recovery left the audit breaker open");
        }
        if summary.startup_complete && !summary.more_work && bridge.is_ready() {
            return Ok(bridge);
        }
        if !summary.more_work || summary.recovered == 0 {
            bail!("sandbox startup recovery stalled after {pages} pages ({recovered} recovered)");
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ServiceIdentityMetadata {
    schema_revision: u16,
    service_instance: SecurityDigest,
    backend_generation: BackendGeneration,
}

pub(crate) fn load_or_create_service_identity(
    root: &Path,
    expected_instance: &str,
    pending_intents: bool,
) -> Result<BackendGeneration> {
    let expected_instance = SecurityDigest::parse(expected_instance)?;
    let metadata_path = root.join(SERVICE_IDENTITY_FILE);
    match fs::symlink_metadata(&metadata_path) {
        Ok(metadata) => {
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > MAX_SERVICE_IDENTITY_BYTES
                || is_windows_reparse(&metadata)
            {
                bail!("invalid sandbox service identity metadata");
            }
            let bytes = fs::read(&metadata_path).context("read sandbox service identity")?;
            if bytes.len() as u64 > MAX_SERVICE_IDENTITY_BYTES {
                bail!("sandbox service identity metadata exceeds limit");
            }
            let recorded: ServiceIdentityMetadata =
                serde_json::from_slice(&bytes).context("parse sandbox service identity")?;
            if recorded.schema_revision != 1 || recorded.service_instance != expected_instance {
                bail!("sandbox service identity mismatch");
            }
            Ok(recorded.backend_generation)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if pending_intents {
                bail!("sandbox service identity missing beside pending execution intents");
            }
            let generation = BackendGeneration::new(1)?;
            let recorded = ServiceIdentityMetadata {
                schema_revision: 1,
                service_instance: expected_instance,
                backend_generation: generation,
            };
            let bytes = serde_json::to_vec(&recorded)?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&metadata_path)
                .context("create sandbox service identity")?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            Ok(generation)
        }
        Err(error) => Err(error).context("inspect sandbox service identity"),
    }
}

#[cfg(windows)]
pub(crate) fn is_windows_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
pub(crate) fn is_windows_reparse(_: &fs::Metadata) -> bool {
    false
}
