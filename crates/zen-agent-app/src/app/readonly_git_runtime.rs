//! Registration is server configuration, never a model-supplied executable.
use super::readonly_git_admission::digest;
use super::sandbox_process_bridge::SandboxProcessBridge;
use anyhow::{ensure, Result};
use std::{path::PathBuf, sync::Arc};
use zen_agent_adapters::{copy_readonly_git_workload, ReadonlyGitPrivateDirectory};
use zen_agent_domain::{BackendHealth, BackendKind, SecurityDigest};

#[derive(Debug, Clone)]
pub struct ReadonlyGitWorkloadRegistration {
    pub bundle_root: PathBuf,
    pub expected_worker_sha256: SecurityDigest,
}

pub(crate) struct ReadonlyGitRuntime {
    pub(crate) registration: ReadonlyGitWorkloadRegistration,
    pub(crate) staging_root: PathBuf,
    pub(crate) image_platform: String,
    pub(crate) image_digest: SecurityDigest,
    pub(crate) descriptor_digest: SecurityDigest,
    pub(crate) grammar_digest: SecurityDigest,
    pub(crate) manifest_digest: SecurityDigest,
    pub(crate) bridge: Arc<SandboxProcessBridge>,
    bundle_digest: SecurityDigest,
    bundle: ReadonlyGitPrivateDirectory,
}

impl ReadonlyGitRuntime {
    pub(crate) fn register(
        registration: ReadonlyGitWorkloadRegistration,
        staging_root: PathBuf,
        image_platform: String,
        image_digest: SecurityDigest,
        bridge: Arc<SandboxProcessBridge>,
    ) -> Result<Self> {
        let bundle = ReadonlyGitPrivateDirectory::create(&staging_root)?;
        let copy = bundle.create_directory("workload")?;
        let manifest_digest = copy_readonly_git_workload(
            &registration.bundle_root,
            &copy,
            &registration.expected_worker_sha256,
        )?;
        let manifest = zen_agent_sandbox_init::WorkloadBundleManifest::load_and_verify_linux_abi(
            &copy,
            &image_platform,
        )
        .map_err(|_| anyhow::anyhow!("git.workload.unsupported_abi"))?;
        ensure!(
            manifest.entry == "zen-agent-git-query"
                && manifest.interpreter.is_none()
                && manifest.dependencies.is_empty()
                && manifest.entry_sha256 == registration.expected_worker_sha256.as_str(),
            "git.workload.invalid_contract"
        );
        let grammar_digest = digest(&serde_json::to_vec(&serde_json::json!({
            "schema_revision":zen_agent_domain::READONLY_GIT_QUERY_REVISION,
            "argv":["/.zen-bundle/zen-agent-git-query","--protocol",zen_agent_domain::READONLY_GIT_QUERY_REVISION],
            "stdin_bytes":65536,"reply_bytes":65536,"snapshot_bytes":268435456,
            "execution_view_bytes":zen_agent_adapters::READONLY_GIT_EXECUTION_VIEW_BYTES,
            "max_entries":10000,"network":"none","environment":"empty",
        }))?)?;
        let descriptor_digest = digest(&serde_json::to_vec(
            &serde_json::json!({"revision":"v0.22.0-git-descriptor-v1","grammar":grammar_digest,"worker":registration.expected_worker_sha256,"manifest":manifest_digest,"image":image_digest,"platform":image_platform}),
        )?)?;
        let bundle_digest = bundle.digest()?;
        Ok(Self {
            registration,
            staging_root,
            image_platform,
            image_digest,
            descriptor_digest,
            grammar_digest,
            manifest_digest,
            bridge,
            bundle_digest,
            bundle,
        })
    }
    pub(crate) fn revalidate(&self) -> Result<()> {
        ensure!(
            self.bundle.digest()? == self.bundle_digest,
            "git.workload.resource_changed"
        );
        // Validate the original registered files through a bounded pinned copy,
        // so a missing/replaced artifact cannot be hidden by readiness caching.
        let temporary = ReadonlyGitPrivateDirectory::create(&self.staging_root)?;
        let copy = temporary.create_directory("workload")?;
        ensure!(
            copy_readonly_git_workload(
                &self.registration.bundle_root,
                &copy,
                &self.registration.expected_worker_sha256
            )? == self.manifest_digest,
            "git.workload.resource_changed"
        );
        Ok(())
    }
    pub(crate) async fn ready(&self) -> bool {
        self.revalidate().is_ok()
            && matches!(self.bridge.backend_health().await, BackendHealth::Ready(attestation) if attestation.backend() == BackendKind::Docker && attestation.image_digest() == Some(&self.image_digest))
    }
}
