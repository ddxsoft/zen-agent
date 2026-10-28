//! Fixed Docker backend registered in the original recovered service namespace.
use crate::sandbox_execution::document_export::DocumentWorkloadRegistration;
use std::sync::Arc;
use zen_agent_adapters::{FilesystemWorkspaceOutputBroker, ReadonlyGitPrivateDirectory};
use zen_agent_domain::{document_delivery::*, mobile_access::*};
use zen_agent_ports::{document_delivery::*, mobile_outputs::OutputStorePort};
type FixedDockerRuntime = zen_agent_adapters::DockerSandboxRuntime<
    zen_agent_adapters::ProcessDockerCliTransport,
    zen_agent_adapters::EmptyProductionDockerActivationEnvironmentProvider,
>;

struct OwnedBackend {
    inner: Arc<dyn DocumentEnginePort>,
    runtime: Arc<FixedDockerRuntime>,
    original: Arc<FixedDockerRuntime>,
    _metadata: ReadonlyGitPrivateDirectory,
}
#[async_trait::async_trait]
impl DocumentEnginePort for OwnedBackend {
    fn identity(&self) -> AccessResult<DocumentEngineIdentity> {
        if !matches!(
            self.runtime.health(),
            zen_agent_domain::BackendHealth::Ready(_)
        ) || !matches!(
            self.original.health(),
            zen_agent_domain::BackendHealth::Ready(_)
        ) {
            return Err(setup());
        }
        self.inner.identity()
    }
    async fn cancel_pending(&self, input: &DocumentEngineInput) -> AccessResult<()> {
        self.inner.cancel_pending(input).await
    }
    async fn execute(
        &self,
        input: DocumentEngineInput,
        cancel: tokio_util::sync::CancellationToken,
    ) -> AccessResult<DocumentEngineOutcome> {
        self.inner.execute(input, cancel).await
    }
}
fn setup() -> AccessError {
    AccessError::new("setup_needed", 503, false)
}
impl crate::ZenAgentApp {
    /// Called once by startup recovery, before document or Git work is admitted.
    pub async fn recover_document_staging_before_admission(&self) -> AccessResult<()> {
        if !self.document_recovery_ready().await {
            return Err(setup());
        }
        let base = self
            .architecture()
            .options()
            .production_docker_runtime
            .as_ref()
            .ok_or_else(setup)?;
        ReadonlyGitPrivateDirectory::recover_abandoned_before_admission(&base.service_root().root)
            .map_err(|_| setup())?;
        Ok(())
    }
    pub async fn document_recovery_ready(&self) -> bool {
        let options = self.architecture().options();
        let Some(bridge) = options.sandbox_process_bridge.as_ref() else {
            return false;
        };
        let Some(handoff) = options.scoped_approval_handoff.as_ref() else {
            return false;
        };
        bridge.is_ready()
            && matches!(
                bridge.backend_health().await,
                zen_agent_domain::BackendHealth::Ready(_)
            )
            && handoff.effect_gate_ready().await.unwrap_or(false)
    }
    /// Startup can retire an old request without rebuilding its private input or dispatching it.
    pub async fn retire_document_approval(&self, id: &str) -> AccessResult<()> {
        self.architecture()
            .options()
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(setup)?
            .abandon_document_request(id, false)
            .await
            .map_err(|_| setup())
    }
    pub async fn document_delivery_docker_engine(
        &self,
        owner: OwnerKey,
        store: Arc<dyn DocumentExportStorePort>,
        outputs: Arc<dyn OutputStorePort>,
        mut registration: DocumentWorkloadRegistration,
    ) -> AccessResult<Arc<dyn DocumentEnginePort>> {
        if !self.document_recovery_ready().await {
            return Err(setup());
        }
        registration.engine.validate().map_err(|_| setup())?;
        let base = self
            .architecture()
            .options()
            .production_docker_runtime
            .as_ref()
            .ok_or_else(setup)?;
        let metadata =
            ReadonlyGitPrivateDirectory::create(&base.service_root().root).map_err(|_| setup())?;
        let id = &registration.engine.image_digest;
        let identity=serde_json::to_vec(&serde_json::json!({"schema_revision":"v0.20.0-image-identity-v1","image":id,"platform":"linux/amd64","index_digest":null,"manifest_digest":id,"config_digest":id})).map_err(|_|setup())?;
        let path = metadata
            .write_source_binding(&identity)
            .map_err(|_| setup())?;
        let mut config = base.config().clone();
        config.image = id.clone();
        config.image_identity = zen_agent_core::DockerImageIdentityProfileConfig {
            platform: "linux/amd64".into(),
            index_digest: None,
            manifest_digest: id.clone(),
            config_digest: id.clone(),
            metadata_path: path.to_string_lossy().into_owned(),
            metadata_sha256: document_sha256(&identity),
        };
        config.memory_mb = 512;
        config.cpu_millis = 1000;
        config.pids_limit = 64;
        config.tmpfs_mb = 32;
        config.writable_layer_mb = 1;
        config.scratch_mb = 32;
        config.output_mb = 16;
        config.timeout_seconds = 30;
        config.max_input_bytes = 65536;
        config.max_output_bytes = 65536;
        config.container_identity = zen_agent_core::DockerContainerIdentityProfileConfig {
            uid: 65532,
            gid: 65532,
        };
        config.inode_limits = zen_agent_core::DockerInodeLimitProfileConfig {
            tmpfs: 256,
            scratch: 256,
            output: 32,
        };
        config.snapshot_max_entries = 64;
        let runtime = Arc::new(base.for_fixed_image(config).await.map_err(|_| setup())?);
        let broker = Arc::new(
            FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
                base.service_root().clone(),
                base.generation(),
            )
            .map_err(|_| setup())?,
        );
        registration.staging_root = base.service_root().root.clone();
        let engine = self
            .document_delivery_engine(owner, store, outputs, registration, runtime.clone(), broker)
            .await?;
        Ok(Arc::new(OwnedBackend {
            inner: engine,
            runtime,
            original: base.clone(),
            _metadata: metadata,
        }))
    }
}
