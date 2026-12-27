use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use zen_agent_core::DockerSandboxProfileConfig;
use zen_agent_domain::{
    BackendGeneration, BackendHealth, BackendKind, BoundedStdioExchange, BoundedStdioReply,
    CapabilitySet, EnvironmentPolicy, ProcessOperationKind, ProcessSessionHandle, ProcessSessionId,
    ReconcileOutcome, ReconcileRequest, RiskClass, SandboxAttestation, SandboxErrorCode,
    SandboxExecRequest, SandboxExecResult, SandboxExecutionPlan, SandboxLease, SandboxLeaseState,
    SandboxPrepareRequest, SandboxProbeRequest, SandboxRuntimeError, SandboxTermination,
    SecurityDigest,
};
use zen_agent_sandbox_protocol::{Frame, ProtocolLimits};

pub mod control;
pub mod environment;
pub mod inspect;
pub mod lifecycle;
pub mod prepare;
pub mod snapshot;
pub mod spec;
pub use control::{
    build_docker_invocation, create_verified_docker_canary, docker_adapter_supported_controls,
    docker_container_is_absent, parse_docker_canary_identity, parse_docker_image_identity,
    parse_docker_info_storage_driver, parse_docker_version_identity,
    reject_hostile_docker_environment, verify_cli_authority, verify_cli_file_identity,
    verify_local_endpoint_identity,
    DockerCanaryControl, DockerCanaryIdentity, DockerControlPlane, DockerImageIdentity,
    DockerOperation, DockerVersionIdentity, ProcessDockerCliTransport,
};
pub use environment::EmptyProductionDockerActivationEnvironmentProvider;
pub use inspect::verify_docker_prepared_inspect;
pub use lifecycle::{
    activate_prepared_docker_one_shot, activate_prepared_docker_process_session,
    build_docker_start_invocation, collect_successful_docker_lease, drive_one_shot_attached,
    parse_docker_create_discovery_ids, parse_docker_discovery_ids,
    parse_docker_reconcile_observation, reconcile_docker_artifact, reconcile_docker_startup,
    terminate_attached_docker_session, terminate_prepared_docker_lease, DockerArtifactState,
    DockerAttachedSession, DockerLifecycleControl, DockerLocalBreaker, DockerOneShotProtocol,
    DockerProcessSessionProtocol, DockerReconcileObservation, DockerRecoveryControl,
    DockerStartupReconcileResult, DockerSuccessfulOutputControl,
};
pub use prepare::{prepare_stopped_docker_container, DockerPrepareControl, DockerPreparedLease};
pub use snapshot::{
    bounded_snapshot_digest, copy_bounded_snapshot_inputs, inspect_docker_service_root_policy, measure_snapshot_tree,
    DockerControlMount, DockerOutputCandidate, DockerOutputLimits, DockerSealedSnapshot,
    DockerSnapshotRequest, DockerSnapshotStore,
};
pub use spec::{
    build_docker_create_invocation, DockerCreateRecoveryIdentity, DockerPreparedSpecInput,
    INIT_PATH,
};

const MAX_INVOCATION_ARGV_BYTES: usize = 64 * 1024;
const MAX_INVOCATION_STDIN_BYTES: usize = 1024 * 1024;
const MAX_CONTROL_OUTPUT_BYTES: usize = 16 * 1024 * 1024 * 1024;
const MAX_CONTROL_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) fn open_regular_file_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(path)
}

#[derive(Clone, PartialEq, Eq)]
pub struct DockerInvocation {
    program: PathBuf,
    argv: Vec<String>,
    environment: BTreeMap<String, String>,
    stdin: Vec<u8>,
    timeout: Duration,
    max_output_bytes: usize,
    env_clear: bool,
}

impl fmt::Debug for DockerInvocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DockerInvocation")
            .field("program", &self.program)
            .field("argv", &self.argv)
            .field(
                "environment_names",
                &self.environment.keys().collect::<Vec<_>>(),
            )
            .field("stdin_bytes", &self.stdin.len())
            .field("timeout", &self.timeout)
            .field("max_output_bytes", &self.max_output_bytes)
            .field("env_clear", &self.env_clear)
            .finish()
    }
}

impl DockerInvocation {
    pub fn new(
        program: PathBuf,
        argv: Vec<String>,
        environment: BTreeMap<String, String>,
        stdin: Vec<u8>,
        timeout: Duration,
        max_output_bytes: usize,
    ) -> Result<Self, DockerTransportError> {
        let argv_bytes = argv.iter().try_fold(0usize, |total, value| {
            if value.as_bytes().contains(&0) {
                return Err(DockerTransportError::InvalidInvocation);
            }
            total
                .checked_add(value.len())
                .ok_or(DockerTransportError::InvalidInvocation)
        })?;
        let environment_valid = environment.iter().all(|(name, value)| {
            !name.is_empty()
                && name.len() <= 128
                && !name.as_bytes().contains(&0)
                && value.len() <= 4096
                && !value.as_bytes().contains(&0)
        });
        if !program.is_absolute()
            || program.as_os_str().is_empty()
            || argv.is_empty()
            || argv.len() > 256
            || argv_bytes > MAX_INVOCATION_ARGV_BYTES
            || !environment_valid
            || stdin.len() > MAX_INVOCATION_STDIN_BYTES
            || timeout.is_zero()
            || timeout > MAX_CONTROL_TIMEOUT
            || !(1..=MAX_CONTROL_OUTPUT_BYTES).contains(&max_output_bytes)
        {
            return Err(DockerTransportError::InvalidInvocation);
        }
        Ok(Self {
            program,
            argv,
            environment,
            stdin,
            timeout,
            max_output_bytes,
            env_clear: true,
        })
    }

    pub fn program(&self) -> &Path {
        &self.program
    }
    pub fn argv(&self) -> &[String] {
        &self.argv
    }
    pub fn environment(&self) -> &BTreeMap<String, String> {
        &self.environment
    }
    pub fn stdin(&self) -> &[u8] {
        &self.stdin
    }
    pub const fn timeout(&self) -> Duration {
        self.timeout
    }
    pub const fn max_output_bytes(&self) -> usize {
        self.max_output_bytes
    }
    pub const fn env_clear(&self) -> bool {
        self.env_clear
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerCommandOutput {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerTransportError {
    InvalidInvocation,
    HostileEnvironment,
    SpawnFailed,
    TimedOut,
    OutputLimitExceeded,
    ProtocolFailure,
    ProtocolTruncated,
}

impl fmt::Display for DockerTransportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidInvocation => "invalid bounded Docker invocation",
            Self::HostileEnvironment => "hostile Docker parent environment",
            Self::SpawnFailed => "Docker process could not be started",
            Self::TimedOut => "Docker control operation timed out",
            Self::OutputLimitExceeded => "Docker control output exceeded its limit",
            Self::ProtocolFailure => "Docker control protocol failed",
            Self::ProtocolTruncated => "Docker control protocol ended before a complete frame",
        })
    }
}

impl std::error::Error for DockerTransportError {}

#[async_trait]
pub trait DockerAttachedProcess: Send {
    async fn write_frame(
        &mut self,
        frame: &Frame,
        limits: ProtocolLimits,
    ) -> Result<(), DockerTransportError>;

    async fn read_frame(&mut self, limits: ProtocolLimits) -> Result<Frame, DockerTransportError>;

    async fn wait(&mut self) -> Result<i32, DockerTransportError>;

    async fn kill(&mut self) -> Result<(), DockerTransportError>;
}

#[async_trait]
pub trait DockerCliTransport: Send + Sync {
    async fn output(
        &self,
        invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, DockerTransportError>;

    async fn spawn_attached(
        &self,
        invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, DockerTransportError>;
}

#[derive(Clone, PartialEq, Eq)]
struct RedactedBytes(Vec<u8>);

impl fmt::Debug for RedactedBytes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedActivationEnvironment {
    variables: BTreeMap<String, RedactedBytes>,
    secrets: BTreeMap<String, RedactedBytes>,
}

impl fmt::Debug for ResolvedActivationEnvironment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResolvedActivationEnvironment")
            .field("variable_names", &self.variables.keys().collect::<Vec<_>>())
            .field(
                "secret_references",
                &self.secrets.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl ResolvedActivationEnvironment {
    pub fn new(
        policy: &EnvironmentPolicy,
        variables: BTreeMap<String, Vec<u8>>,
        secrets: BTreeMap<String, Vec<u8>>,
        max_bytes: usize,
    ) -> Result<Self, SandboxRuntimeError> {
        if variables.keys().collect::<BTreeSet<_>>()
            != policy.variable_names().iter().collect::<BTreeSet<_>>()
            || secrets.keys().collect::<BTreeSet<_>>()
                != policy.secret_references().iter().collect::<BTreeSet<_>>()
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        let total = variables
            .iter()
            .chain(&secrets)
            .try_fold(0usize, |total, (name, value)| {
                total.checked_add(name.len())?.checked_add(value.len())
            })
            .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))?;
        if max_bytes == 0 || max_bytes > MAX_INVOCATION_STDIN_BYTES || total > max_bytes {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        Ok(Self {
            variables: variables
                .into_iter()
                .map(|(name, value)| (name, RedactedBytes(value)))
                .collect(),
            secrets: secrets
                .into_iter()
                .map(|(name, value)| (name, RedactedBytes(value)))
                .collect(),
        })
    }

    pub fn protocol_environment(&self) -> Result<BTreeMap<String, String>, SandboxRuntimeError> {
        let mut environment = BTreeMap::new();
        for (name, value) in self.variables.iter().chain(&self.secrets) {
            let value = std::str::from_utf8(&value.0).map_err(|_| {
                SandboxRuntimeError::from_code(SandboxErrorCode::ExecutionPlanStale)
            })?;
            if environment.insert(name.clone(), value.to_owned()).is_some() {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::ExecutionPlanStale,
                ));
            }
        }
        Ok(environment)
    }

    fn validate_policy(&self, policy: &EnvironmentPolicy) -> Result<(), SandboxRuntimeError> {
        if self.variables.keys().collect::<BTreeSet<_>>()
            != policy.variable_names().iter().collect::<BTreeSet<_>>()
            || self.secrets.keys().collect::<BTreeSet<_>>()
                != policy.secret_references().iter().collect::<BTreeSet<_>>()
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        Ok(())
    }
}

#[async_trait]
pub trait DockerActivationEnvironmentProvider: Send + Sync {
    fn identity_digest(&self) -> &SecurityDigest;

    async fn resolve(
        &self,
        policy: &EnvironmentPolicy,
        expected_identity: &SecurityDigest,
    ) -> Result<ResolvedActivationEnvironment, SandboxRuntimeError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerServiceRootPolicy {
    pub root: PathBuf,
    pub service_identity: String,
    pub allowed_write_principals: BTreeSet<String>,
}

type PreparedLease = Arc<tokio::sync::Mutex<DockerPreparedLease>>;
type PreparedLeaseRegistry = Arc<tokio::sync::Mutex<HashMap<String, Option<PreparedLease>>>>;
type PendingPreparedActivation<T, E, C> = (DockerSandboxRuntime<T, E>, PreparedLease, Arc<C>);

pub struct DockerSandboxRuntime<T, E> {
    config: DockerSandboxProfileConfig,
    service_root: DockerServiceRootPolicy,
    generation: BackendGeneration,
    environment_provider_digest: SecurityDigest,
    transport: Arc<T>,
    environment_provider: Arc<E>,
    prepared: PreparedLeaseRegistry,
    sessions: Arc<tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<RuntimeSession>>>>>,
    completed_sessions: Arc<tokio::sync::Mutex<HashMap<String, CompletedSession>>>,
    completed_leases: Arc<tokio::sync::Mutex<HashMap<String, SecurityDigest>>>,
    breaker: Arc<DockerLocalBreaker>,
    service_instance: String,
}

struct RuntimeSession {
    handle: ProcessSessionHandle,
    attached: DockerAttachedSession,
    prepared: Arc<tokio::sync::Mutex<DockerPreparedLease>>,
}

struct CompletedSession {
    handle: ProcessSessionHandle,
    evidence_digest: SecurityDigest,
}

struct PreparedActivationCancellationGuard<T, E, C>
where
    T: DockerCliTransport + 'static,
    E: DockerActivationEnvironmentProvider + 'static,
    C: DockerRecoveryControl + 'static,
{
    pending: Option<PendingPreparedActivation<T, E, C>>,
}

impl<T, E, C> PreparedActivationCancellationGuard<T, E, C>
where
    T: DockerCliTransport + 'static,
    E: DockerActivationEnvironmentProvider + 'static,
    C: DockerRecoveryControl + 'static,
{
    fn disarm(&mut self) {
        self.pending = None;
    }
}

impl<T, E, C> Drop for PreparedActivationCancellationGuard<T, E, C>
where
    T: DockerCliTransport + 'static,
    E: DockerActivationEnvironmentProvider + 'static,
    C: DockerRecoveryControl + 'static,
{
    fn drop(&mut self) {
        if let Some((runtime, prepared, control)) = self.pending.take() {
            if let Ok(executor) = tokio::runtime::Handle::try_current() {
                executor.spawn(async move {
                    let _ = runtime
                        .finish_abandoned_prepared(prepared, control.as_ref())
                        .await;
                });
            } else {
                runtime
                    .breaker
                    .open("cancelled activation without cleanup executor");
            }
        }
    }
}

struct ProcessSessionCancellationGuard<T, E, C>
where
    T: DockerCliTransport + 'static,
    E: DockerActivationEnvironmentProvider + 'static,
    C: DockerRecoveryControl + 'static,
{
    pending: Option<(DockerSandboxRuntime<T, E>, ProcessSessionHandle, Arc<C>)>,
}

impl<T, E, C> ProcessSessionCancellationGuard<T, E, C>
where
    T: DockerCliTransport + 'static,
    E: DockerActivationEnvironmentProvider + 'static,
    C: DockerRecoveryControl + 'static,
{
    fn disarm(&mut self) {
        self.pending = None;
    }
}

impl<T, E, C> Drop for ProcessSessionCancellationGuard<T, E, C>
where
    T: DockerCliTransport + 'static,
    E: DockerActivationEnvironmentProvider + 'static,
    C: DockerRecoveryControl + 'static,
{
    fn drop(&mut self) {
        if let Some((runtime, handle, control)) = self.pending.take() {
            if let Ok(executor) = tokio::runtime::Handle::try_current() {
                executor.spawn(async move {
                    let _ = runtime
                        .finalize_process_session_with_control(&handle, control.as_ref())
                        .await;
                });
            } else {
                runtime
                    .breaker
                    .open("cancelled process session without cleanup executor");
            }
        }
    }
}

impl<T, E> Clone for DockerSandboxRuntime<T, E> {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            service_root: self.service_root.clone(),
            generation: self.generation,
            environment_provider_digest: self.environment_provider_digest.clone(),
            transport: Arc::clone(&self.transport),
            environment_provider: Arc::clone(&self.environment_provider),
            prepared: Arc::clone(&self.prepared),
            sessions: Arc::clone(&self.sessions),
            completed_sessions: Arc::clone(&self.completed_sessions),
            completed_leases: Arc::clone(&self.completed_leases),
            breaker: Arc::clone(&self.breaker),
            service_instance: self.service_instance.clone(),
        }
    }
}

impl<T, E> DockerSandboxRuntime<T, E>
where
    T: DockerCliTransport + 'static,
    E: DockerActivationEnvironmentProvider + 'static,
{
    pub fn new(
        config: DockerSandboxProfileConfig,
        mut service_root: DockerServiceRootPolicy,
        generation: BackendGeneration,
        transport: Arc<T>,
        environment_provider: Arc<E>,
    ) -> Result<Self, SandboxRuntimeError> {
        config
            .validate()
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
        verify_service_root(&mut service_root)?;
        let metadata_path = Path::new(&config.image_identity.metadata_path);
        let metadata = std::fs::symlink_metadata(metadata_path)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
        let canonical_metadata = std::fs::canonicalize(metadata_path)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || !canonical_metadata.starts_with(&service_root.root)
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        control::verify_service_path_chain(metadata_path, &service_root)?;
        let environment_provider_digest = environment_provider.identity_digest().clone();
        let mut identity = Sha256::new();
        identity.update(b"zen-agent-docker-service-instance-v1\0");
        identity.update(service_root.root.to_string_lossy().as_bytes());
        identity.update(b"\0");
        identity.update(service_root.service_identity.as_bytes());
        for principal in &service_root.allowed_write_principals {
            identity.update(b"\0");
            identity.update(principal.as_bytes());
        }
        let service_instance = format!("sha256:{:x}", identity.finalize());
        Ok(Self {
            config,
            service_root,
            generation,
            environment_provider_digest,
            transport,
            environment_provider,
            prepared: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            sessions: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            completed_sessions: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            completed_leases: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            breaker: Arc::new(DockerLocalBreaker::new()),
            service_instance,
        })
    }

    pub const fn generation(&self) -> BackendGeneration {
        self.generation
    }

    pub fn environment_provider_digest(&self) -> &SecurityDigest {
        &self.environment_provider_digest
    }

    pub fn config(&self) -> &DockerSandboxProfileConfig {
        &self.config
    }

    pub fn service_root(&self) -> &DockerServiceRootPolicy {
        &self.service_root
    }

    pub fn service_instance(&self) -> &str {
        &self.service_instance
    }

    /// Register another fixed image in this already-recovered service namespace.
    /// It shares endpoint, environment identity, root and generation, so the
    /// original startup reconciler also owns all of its future persisted claims.
    /// Never rescan the namespace here: the original runtime may already be live.
    pub async fn for_fixed_image(
        &self,
        config: DockerSandboxProfileConfig,
    ) -> Result<Self, SandboxRuntimeError> {
        self.require_admission_ready()?;
        if config.control != self.config.control {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        let fork = Self::new(
            config,
            self.service_root.clone(),
            self.generation,
            self.transport.clone(),
            self.environment_provider.clone(),
        )?;
        let attestation = zen_agent_ports::SandboxRuntimePort::probe(
            &fork,
            SandboxProbeRequest {
                backend: BackendKind::Docker,
                required_controls: CapabilitySet::new([]),
            },
        )
        .await
        .map_err(|error| {
            quarantine_canary_cleanup_failure(&self.breaker, &error);
            error
        })?;
        self.require_admission_ready()?;
        if fork.service_instance != self.service_instance
            || fork.environment_provider_digest != self.environment_provider_digest
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        // This fresh in-memory adapter owns no pre-existing claims. Their full
        // namespace reconciliation was completed by `self` before registration.
        fork.complete_startup_reconciliation(
            attestation,
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
        )?;
        Ok(fork)
    }

    pub fn health(&self) -> BackendHealth {
        self.breaker.health()
    }

    fn require_admission_ready(&self) -> Result<SandboxAttestation, SandboxRuntimeError> {
        match self.breaker.health() {
            BackendHealth::Ready(attestation) => Ok(attestation),
            BackendHealth::Unavailable(error) => Err(error),
        }
    }

    pub async fn resolve_activation_environment(
        &self,
        policy: &EnvironmentPolicy,
        max_bytes: usize,
    ) -> Result<BTreeMap<String, String>, SandboxRuntimeError> {
        if self.environment_provider.identity_digest() != &self.environment_provider_digest {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        let resolved = self
            .environment_provider
            .resolve(policy, &self.environment_provider_digest)
            .await?;
        if self.environment_provider.identity_digest() != &self.environment_provider_digest {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        resolved.validate_policy(policy)?;
        let environment = resolved.protocol_environment()?;
        let total = environment.iter().try_fold(0usize, |total, (name, value)| {
            total.checked_add(name.len())?.checked_add(value.len())
        });
        if max_bytes == 0
            || max_bytes > MAX_INVOCATION_STDIN_BYTES
            || total.is_none_or(|n| n > max_bytes)
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        Ok(environment)
    }

    /// Produces a stopped, fully inspected container plus the exact evidence record that the
    /// coordinator must persist before activation. No start operation exists on this path.
    pub async fn prepare_stopped(
        &self,
        plan: &SandboxExecutionPlan,
        request: SandboxPrepareRequest,
    ) -> Result<DockerPreparedLease, SandboxRuntimeError> {
        let startup_attestation = self.require_admission_ready()?;
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        let attestation = match control.probe(plan.required_controls()).await {
            Ok(attestation) => attestation,
            Err(error) => {
                quarantine_canary_cleanup_failure(&self.breaker, &error);
                return Err(error);
            }
        };
        if attestation.generation() != self.generation {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        if attestation != startup_attestation {
            self.breaker
                .open("docker attestation changed after startup");
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        attestation.verify_plan(plan)?;
        let snapshot_store =
            DockerSnapshotStore::new(self.service_root.clone(), self.config.snapshot_max_entries)?;
        let approved = plan
            .approved_resource_bindings()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let snapshot = if plan.process().operation == ProcessOperationKind::McpStdioServer
            && plan.risk().classes().contains(&RiskClass::WorkspaceWrite)
        {
            let capability =
                || SandboxRuntimeError::from_code(SandboxErrorCode::CapabilityMismatch);
            let executable = std::fs::canonicalize(plan.executable().display_path())
                .map_err(|_| capability())?;
            let bundle_source = executable
                .parent()
                .ok_or_else(capability)?
                .to_path_buf();
            let bundle_binding = plan.inputs().iter().find(|binding| {
                std::fs::canonicalize(binding.display_path())
                    .ok()
                    .as_deref()
                    == Some(bundle_source.as_path())
            });
            snapshot_store.seal_mcp_write_bundle_owned(
                plan.execution_id(),
                bundle_binding,
                &bundle_source,
                &approved,
                plan.resources().max_input_bytes(),
                &self.service_instance,
                self.generation,
            )?
        } else {
            snapshot_store.seal_plan_bindings_owned(
                plan.execution_id(),
                plan.authorization_root(),
                &approved,
                if plan.process().operation == ProcessOperationKind::ReadonlyGitQuery {
                    crate::tools::READONLY_GIT_EXECUTION_VIEW_BYTES
                } else if plan.process().operation == ProcessOperationKind::DocumentRender {
                    zen_agent_domain::document_delivery::DOCUMENT_EXECUTION_VIEW_MAX
                } else {
                    plan.resources().max_input_bytes()
                },
                &self.service_instance,
                self.generation,
            )?
        };
        let docker_config_root = self.service_root.root.join("docker-control-config");
        let result = prepare_stopped_docker_container(
            &self.config,
            &docker_config_root,
            self.generation,
            &self.service_instance,
            plan,
            &attestation,
            request,
            snapshot,
            &control,
        )
        .await;
        if let Err(error) = &result {
            quarantine_prepare_cleanup_failure(&self.breaker, error);
        }
        result
    }

    pub async fn activate_prepared_one_shot(
        &self,
        prepared: &mut DockerPreparedLease,
        request: SandboxExecRequest,
    ) -> Result<SandboxExecResult, SandboxRuntimeError> {
        self.require_admission_ready()?;
        let environment = self
            .resolve_activation_environment(
                prepared.environment_policy(),
                usize::try_from(prepared.max_input_bytes()).unwrap_or(usize::MAX),
            )
            .await?;
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        let result = activate_prepared_docker_one_shot(
            &self.config,
            &self.service_root.root.join("docker-control-config"),
            prepared,
            request,
            environment,
            &control,
            &control,
        )
        .await;
        if result.as_ref().is_err_and(|error| {
            matches!(
                error.code(),
                SandboxErrorCode::StartAmbiguous | SandboxErrorCode::TerminationFailed
            )
        }) {
            self.breaker.open("one-shot activation outcome uncertain");
        }
        result
    }

    async fn activate_prepared_process_session(
        &self,
        prepared_entry: Arc<tokio::sync::Mutex<DockerPreparedLease>>,
        request: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        self.require_admission_ready()?;
        let control = Arc::new(DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        ));
        self.activate_prepared_process_session_with_control(prepared_entry, request, control)
            .await
    }

    async fn activate_prepared_process_session_with_control<
        C: DockerLifecycleControl + DockerRecoveryControl + 'static,
    >(
        &self,
        prepared_entry: Arc<tokio::sync::Mutex<DockerPreparedLease>>,
        request: SandboxExecRequest,
        control: Arc<C>,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        self.require_admission_ready()?;
        let mut prepared = prepared_entry.lock().await;
        let mut cancellation = PreparedActivationCancellationGuard {
            pending: Some((
                self.clone(),
                Arc::clone(&prepared_entry),
                Arc::clone(&control),
            )),
        };
        let max_reply_bytes = request.max_output_bytes();
        let max_exchange_bytes = prepared.max_input_bytes().min(1024 * 1024);
        let environment = match self
            .resolve_activation_environment(
                prepared.environment_policy(),
                usize::try_from(prepared.max_input_bytes()).unwrap_or(usize::MAX),
            )
            .await
        {
            Ok(environment) => environment,
            Err(error) => {
                cancellation.disarm();
                return Err(error);
            }
        };
        let activation = activate_prepared_docker_process_session(
            &self.config,
            &self.service_root.root.join("docker-control-config"),
            &mut prepared,
            request,
            environment,
            control.as_ref(),
        )
        .await;
        let mut attached = match activation {
            Ok(attached) => attached,
            Err(error) => {
                if prepared.lease().state() == SandboxLeaseState::Terminated {
                    drop(prepared);
                    let recorded = self.record_completed_prepared(&prepared_entry).await;
                    cancellation.disarm();
                    recorded?;
                } else {
                    cancellation.disarm();
                }
                if matches!(
                    error.code(),
                    SandboxErrorCode::StartAmbiguous | SandboxErrorCode::TerminationFailed
                ) {
                    self.breaker
                        .open("process-session activation outcome uncertain");
                }
                return Err(error);
            }
        };
        let handle = ProcessSessionHandle::from_running_lease(
            ProcessSessionId::new(),
            prepared.lease(),
            format!("docker-container:v1:{}", prepared.container_id()),
            time::OffsetDateTime::now_utc(),
            max_exchange_bytes,
            max_reply_bytes,
        );
        let handle = match handle {
            Ok(handle) => handle,
            Err(error) => {
                attached.terminate().await;
                drop(prepared);
                let cleanup = self
                    .finish_abandoned_prepared(Arc::clone(&prepared_entry), control.as_ref())
                    .await;
                cancellation.disarm();
                cleanup?;
                return Err(error);
            }
        };
        let key = handle.session_id().to_string();
        let entry = Arc::new(tokio::sync::Mutex::new(RuntimeSession {
            handle: handle.clone(),
            attached,
            prepared: Arc::clone(&prepared_entry),
        }));
        drop(prepared);
        let mut sessions = self.sessions.lock().await;
        if sessions.contains_key(&key) {
            drop(sessions);
            let mut entry = entry.lock().await;
            entry.attached.terminate().await;
            drop(entry);
            let cleanup = self
                .finish_abandoned_prepared(Arc::clone(&prepared_entry), control.as_ref())
                .await;
            cancellation.disarm();
            cleanup?;
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        sessions.insert(key, entry);
        cancellation.disarm();
        Ok(handle)
    }

    async fn record_completed_prepared(
        &self,
        prepared_entry: &Arc<tokio::sync::Mutex<DockerPreparedLease>>,
    ) -> Result<(), SandboxRuntimeError> {
        let prepared = prepared_entry.lock().await;
        if prepared.lease().state() != SandboxLeaseState::Terminated {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::TerminationFailed,
            ));
        }
        let lease_key = prepared.lease().lease_id().to_string();
        let evidence_digest = prepared.record().persistence_digest().clone();
        drop(prepared);
        if !self
            .prepared
            .lock()
            .await
            .get(&lease_key)
            .and_then(Option::as_ref)
            .is_some_and(|candidate| Arc::ptr_eq(candidate, prepared_entry))
        {
            self.breaker
                .open("abandoned activation registry identity changed");
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::TerminationFailed,
            ));
        }
        let mut completed = self.completed_leases.lock().await;
        if completed.len() >= 1_024 && !completed.contains_key(&lease_key) {
            if let Some(evicted_key) = completed.keys().min().cloned() {
                completed.remove(&evicted_key);
            }
        }
        completed.insert(lease_key.clone(), evidence_digest);
        drop(completed);
        let mut registry = self.prepared.lock().await;
        if registry
            .get(&lease_key)
            .and_then(Option::as_ref)
            .is_some_and(|candidate| Arc::ptr_eq(candidate, prepared_entry))
        {
            registry.remove(&lease_key);
        }
        Ok(())
    }

    async fn finish_abandoned_prepared<C: DockerRecoveryControl>(
        &self,
        prepared_entry: Arc<tokio::sync::Mutex<DockerPreparedLease>>,
        control: &C,
    ) -> Result<(), SandboxRuntimeError> {
        let mut prepared = prepared_entry.lock().await;
        if let Err(error) = terminate_prepared_docker_lease(&mut prepared, control).await {
            self.breaker.open(error.detail());
            return Err(error);
        }
        drop(prepared);
        self.record_completed_prepared(&prepared_entry).await
    }

    pub async fn exchange_process_session(
        &self,
        handle: &ProcessSessionHandle,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        self.exchange_process_session_with_control(handle, request, Arc::new(control))
            .await
    }

    async fn exchange_process_session_with_control<C: DockerRecoveryControl + 'static>(
        &self,
        handle: &ProcessSessionHandle,
        request: BoundedStdioExchange,
        control: Arc<C>,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        let key = handle.session_id().to_string();
        let entry = self
            .sessions
            .lock()
            .await
            .get(&key)
            .cloned()
            .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::SessionExpired))?;
        let mut cancellation = ProcessSessionCancellationGuard { pending: None };
        let result = {
            let mut entry = entry.lock().await;
            if &entry.handle != handle {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::SessionExpired,
                ));
            }
            cancellation.pending = Some((self.clone(), handle.clone(), Arc::clone(&control)));
            if let Err(error) = handle.allows_exchange(&request, time::OffsetDateTime::now_utc()) {
                drop(entry);
                let cleanup = self
                    .finalize_process_session_with_control(handle, control.as_ref())
                    .await;
                cancellation.disarm();
                cleanup?;
                return Err(error);
            }
            entry.attached.exchange(request).await
        };
        if result.is_err() {
            let cleanup = self
                .finalize_process_session_with_control(handle, control.as_ref())
                .await;
            cancellation.disarm();
            cleanup?;
        } else {
            cancellation.disarm();
        }
        result
    }

    pub async fn terminate_process_session(
        &self,
        handle: &ProcessSessionHandle,
    ) -> Result<(), SandboxRuntimeError> {
        let control = Arc::new(DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        ));
        let mut cancellation = ProcessSessionCancellationGuard {
            pending: Some((self.clone(), handle.clone(), Arc::clone(&control))),
        };
        let result = self
            .finalize_process_session_with_control(handle, control.as_ref())
            .await;
        cancellation.disarm();
        result.map(|_| ())
    }

    async fn finalize_process_session_with_control<C: DockerRecoveryControl>(
        &self,
        handle: &ProcessSessionHandle,
        control: &C,
    ) -> Result<SandboxTermination, SandboxRuntimeError> {
        let session_key = handle.session_id().to_string();
        let lease_key = handle.lease_id().to_string();
        let session_entry = self.sessions.lock().await.get(&session_key).cloned();
        let Some(session_entry) = session_entry else {
            let completed = self
                .completed_sessions
                .lock()
                .await
                .get(&session_key)
                .is_some_and(|completed| &completed.handle == handle);
            if completed && !self.prepared.lock().await.contains_key(&lease_key) {
                return Ok(SandboxTermination::AlreadyTerminated);
            }
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::SessionExpired,
            ));
        };

        let mut session = session_entry.lock().await;
        if &session.handle != handle {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::SessionExpired,
            ));
        }
        let prepared_entry = Arc::clone(&session.prepared);
        if !self
            .prepared
            .lock()
            .await
            .get(&lease_key)
            .and_then(Option::as_ref)
            .is_some_and(|registered| Arc::ptr_eq(registered, &prepared_entry))
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::SessionExpired,
            ));
        }
        let mut prepared = prepared_entry.lock().await;
        if !process_session_matches_prepared(handle, &prepared) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::SessionExpired,
            ));
        }

        session.attached.terminate().await;
        let outcome = match terminate_prepared_docker_lease(&mut prepared, control).await {
            Ok(outcome) => outcome,
            Err(error) => {
                self.breaker.open(error.detail());
                return Err(error);
            }
        };
        let evidence_digest = prepared.record().persistence_digest().clone();
        drop(prepared);
        drop(session);

        let mut completed = self.completed_sessions.lock().await;
        if completed.len() >= 1_024 && !completed.contains_key(&session_key) {
            if let Some(evicted_key) = completed.keys().min().cloned() {
                completed.remove(&evicted_key);
            }
        }
        completed.insert(
            session_key.clone(),
            CompletedSession {
                handle: handle.clone(),
                evidence_digest,
            },
        );
        drop(completed);

        let mut sessions = self.sessions.lock().await;
        if sessions
            .get(&session_key)
            .is_some_and(|candidate| Arc::ptr_eq(candidate, &session_entry))
        {
            sessions.remove(&session_key);
        }
        drop(sessions);
        let mut prepared = self.prepared.lock().await;
        if prepared
            .get(&lease_key)
            .and_then(Option::as_ref)
            .is_some_and(|candidate| Arc::ptr_eq(candidate, &prepared_entry))
        {
            prepared.remove(&lease_key);
        }
        Ok(outcome)
    }

    async fn terminate_lease_with_control<C: DockerRecoveryControl>(
        &self,
        lease: &mut SandboxLease,
        control: &C,
    ) -> Result<SandboxTermination, SandboxRuntimeError> {
        if lease.state() == SandboxLeaseState::Terminated {
            return Ok(SandboxTermination::AlreadyTerminated);
        }
        let lease_key = lease.lease_id().to_string();
        let prepared_entry = self
            .prepared
            .lock()
            .await
            .get(&lease_key)
            .and_then(Clone::clone);
        let Some(prepared_entry) = prepared_entry else {
            let candidates = self
                .sessions
                .lock()
                .await
                .values()
                .cloned()
                .collect::<Vec<_>>();
            for candidate in candidates {
                if candidate.lock().await.handle.lease_id() == lease.lease_id() {
                    return Err(SandboxRuntimeError::from_code(
                        SandboxErrorCode::LeaseStateInvalid,
                    ));
                }
            }
            let completed = self.completed_sessions.lock().await;
            let presented_digest = lease.prepared_evidence().persistence_digest()?;
            let session_completed = completed.values().any(|entry| {
                entry.handle.lease_id() == lease.lease_id()
                    && entry.evidence_digest == presented_digest
            });
            drop(completed);
            let activation_completed = self
                .completed_leases
                .lock()
                .await
                .get(&lease_key)
                .is_some_and(|digest| digest == &presented_digest);
            if session_completed || activation_completed {
                lease.mark_terminated();
                return Ok(SandboxTermination::AlreadyTerminated);
            }
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        };
        {
            let prepared = prepared_entry.lock().await;
            verify_lease_identity(lease, prepared.lease())?;
        }

        let candidates = self
            .sessions
            .lock()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut session_handle = None;
        for candidate in candidates {
            let session = candidate.lock().await;
            if session.handle.lease_id() == lease.lease_id() {
                if !Arc::ptr_eq(&session.prepared, &prepared_entry) {
                    return Err(SandboxRuntimeError::from_code(
                        SandboxErrorCode::LeaseStateInvalid,
                    ));
                }
                if session_handle.is_some() {
                    let error = SandboxRuntimeError::from_code(SandboxErrorCode::TerminationFailed);
                    self.breaker.open("multiple process sessions for one lease");
                    return Err(error);
                }
                session_handle = Some(session.handle.clone());
            }
        }

        let outcome = if let Some(handle) = session_handle {
            self.finalize_process_session_with_control(&handle, control)
                .await?
        } else {
            let mut prepared = prepared_entry.lock().await;
            let outcome = match terminate_prepared_docker_lease(&mut prepared, control).await {
                Ok(outcome) => outcome,
                Err(error) => {
                    self.breaker.open(error.detail());
                    return Err(error);
                }
            };
            drop(prepared);
            let mut registry = self.prepared.lock().await;
            if registry
                .get(&lease_key)
                .and_then(Option::as_ref)
                .is_some_and(|candidate| Arc::ptr_eq(candidate, &prepared_entry))
            {
                registry.remove(&lease_key);
            }
            outcome
        };
        lease.mark_terminated();
        Ok(outcome)
    }

    pub async fn terminate_prepared(
        &self,
        prepared: &mut DockerPreparedLease,
    ) -> Result<SandboxTermination, SandboxRuntimeError> {
        let lease_id = prepared.lease().lease_id().to_string();
        let candidates = self
            .sessions
            .lock()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for entry in candidates {
            if entry.lock().await.handle.lease_id().to_string() == lease_id {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::LeaseStateInvalid,
                ));
            }
        }
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        match terminate_prepared_docker_lease(prepared, &control).await {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                self.breaker.open(error.detail());
                Err(error)
            }
        }
    }

    pub async fn collect_successful_output(
        &self,
        prepared: &mut DockerPreparedLease,
    ) -> Result<DockerOutputCandidate, SandboxRuntimeError> {
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        match collect_successful_docker_lease(prepared, &control).await {
            Ok(candidate) => Ok(candidate),
            Err(error) => {
                self.breaker.open(error.detail());
                Err(error)
            }
        }
    }

    pub async fn discover_owned_artifacts(&self) -> Result<Vec<String>, SandboxRuntimeError> {
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        match control.discover(&self.service_instance).await {
            Ok(ids) => Ok(ids),
            Err(error) => {
                self.breaker.open(error.detail());
                Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::ReconcileFailed,
                ))
            }
        }
    }

    pub async fn reconcile_persisted(
        &self,
        request: &ReconcileRequest,
    ) -> Result<ReconcileOutcome, SandboxRuntimeError> {
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        match reconcile_docker_artifact(request, self.generation, &self.service_instance, &control)
            .await
        {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                self.breaker.open(error.detail());
                Err(error)
            }
        }
    }

    pub fn complete_startup_reconciliation(
        &self,
        attestation: SandboxAttestation,
        reconciled_claims: BTreeSet<String>,
        discovered: BTreeSet<String>,
        disposed_unclaimed: BTreeSet<String>,
    ) -> Result<(), SandboxRuntimeError> {
        if attestation.backend() != zen_agent_domain::BackendKind::Docker
            || attestation.generation() != self.generation
        {
            self.breaker.open("startup attestation identity mismatch");
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ));
        }
        self.breaker.complete_startup(
            attestation,
            reconciled_claims,
            discovered,
            disposed_unclaimed,
        )
    }

    fn complete_startup_reconciliation_with_filesystem(
        &self,
        attestation: SandboxAttestation,
        result: &DockerStartupReconcileResult,
    ) -> Result<(), SandboxRuntimeError> {
        if attestation.backend() != zen_agent_domain::BackendKind::Docker
            || attestation.generation() != self.generation
        {
            self.breaker.open("startup attestation identity mismatch");
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ));
        }
        self.breaker.complete_startup_with_filesystem(
            attestation,
            result.claimed_container_ids().clone(),
            result.discovered_container_ids().clone(),
            result.disposed_unclaimed_container_ids().clone(),
            result.claimed_filesystem_execution_ids().clone(),
            result.discovered_filesystem_execution_ids().clone(),
            result.disposed_unclaimed_filesystem_ids().clone(),
        )
    }
}

#[async_trait]
impl<T, E> zen_agent_ports::SandboxRuntimePort for DockerSandboxRuntime<T, E>
where
    T: DockerCliTransport + 'static,
    E: DockerActivationEnvironmentProvider + 'static,
{
    async fn probe(
        &self,
        request: SandboxProbeRequest,
    ) -> Result<SandboxAttestation, SandboxRuntimeError> {
        if request.backend != BackendKind::Docker {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        let result = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        )
        .probe(&request.required_controls)
        .await;
        if let Err(error) = &result {
            quarantine_canary_cleanup_failure(&self.breaker, error);
        }
        result
    }

    async fn prepare(
        &self,
        plan: SandboxExecutionPlan,
        request: SandboxPrepareRequest,
    ) -> Result<SandboxLease, SandboxRuntimeError> {
        let key = request.lease_id().to_string();
        {
            let mut prepared = self.prepared.lock().await;
            if prepared.contains_key(&key) {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::LeaseStateInvalid,
                ));
            }
            prepared.insert(key.clone(), None);
        }
        let prepared = match self.prepare_stopped(&plan, request).await {
            Ok(prepared) => prepared,
            Err(error) => {
                self.prepared.lock().await.remove(&key);
                return Err(error);
            }
        };
        let lease = SandboxLease::prepared(prepared.lease().prepared_evidence().clone());
        let entry = Arc::new(tokio::sync::Mutex::new(prepared));
        let mut prepared = self.prepared.lock().await;
        let Some(slot @ None) = prepared.get_mut(&key) else {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        };
        *slot = Some(entry);
        Ok(lease)
    }

    async fn activate_one_shot(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<SandboxExecResult, SandboxRuntimeError> {
        let entry = self.prepared_entry(lease).await?;
        let mut prepared = entry.lock().await;
        verify_public_lease(lease, prepared.lease())?;
        let result = self
            .activate_prepared_one_shot(&mut prepared, request.clone())
            .await;
        sync_public_activation_state(
            lease,
            prepared.lease(),
            zen_agent_domain::ExecutionMode::OneShot,
            &request,
        )?;
        result
    }

    async fn collect_successful_output_candidate(
        &self,
        lease: &mut SandboxLease,
    ) -> Result<Option<zen_agent_domain::BrokeredOutputCandidateEvidence>, SandboxRuntimeError>
    {
        let key = lease.lease_id().to_string();
        let entry = self.prepared_entry(lease).await?;
        let mut prepared = entry.lock().await;
        verify_public_lease(lease, prepared.lease())?;
        if !prepared.output_requested() {
            let termination = self.terminate_prepared(&mut prepared).await?;
            debug_assert!(matches!(
                termination,
                SandboxTermination::Terminated | SandboxTermination::AlreadyTerminated
            ));
            lease.mark_terminated();
            drop(prepared);
            self.prepared.lock().await.remove(&key);
            return Ok(None);
        }
        let candidate = self.collect_successful_output(&mut prepared).await?;
        let captured = async {
            let broker = crate::FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
                self.service_root.clone(),
                self.generation,
            )?;
            let evidence = broker.capture_staged_candidate(&candidate)?;
            if snapshot::preview_tree_files(candidate.root(), candidate.max_entries())?.is_empty() {
                zen_agent_ports::WorkspaceOutputApplyPort::discard(&broker, &evidence).await?;
                return Ok(None);
            }
            Ok(Some(evidence))
        }
        .await;
        lease.mark_terminated();
        drop(prepared);
        self.prepared.lock().await.remove(&key);
        match captured {
            Ok(evidence) => Ok(evidence),
            Err(error) => {
                if candidate.discard().is_err() {
                    self.breaker
                        .open("brokered output candidate cleanup failed after collection");
                    return Err(SandboxRuntimeError::from_code(
                        SandboxErrorCode::TerminationFailed,
                    ));
                }
                Err(error)
            }
        }
    }

    async fn activate_process_session(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        let entry = self.prepared_entry(lease).await?;
        {
            let prepared = entry.lock().await;
            verify_public_lease(lease, prepared.lease())?;
        }
        let session = self
            .activate_prepared_process_session(Arc::clone(&entry), request.clone())
            .await;
        let mut cancellation = session.as_ref().ok().map(|handle| {
            let control = Arc::new(DockerControlPlane::new(
                self.config.clone(),
                self.service_root.clone(),
                self.service_instance.clone(),
                self.generation,
                self.environment_provider_digest.clone(),
                Arc::clone(&self.transport),
            ));
            ProcessSessionCancellationGuard {
                pending: Some((self.clone(), handle.clone(), control)),
            }
        });
        let prepared = entry.lock().await;
        let synced = sync_public_activation_state(
            lease,
            prepared.lease(),
            zen_agent_domain::ExecutionMode::ProcessSession,
            &request,
        );
        if synced.is_ok() {
            if let Some(cancellation) = cancellation.as_mut() {
                cancellation.disarm();
            }
        }
        synced?;
        session
    }

    async fn exchange(
        &self,
        session: &ProcessSessionHandle,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        self.require_admission_ready()?;
        self.exchange_process_session(session, request).await
    }

    async fn terminate(
        &self,
        lease: &mut SandboxLease,
    ) -> Result<SandboxTermination, SandboxRuntimeError> {
        if lease.state() == SandboxLeaseState::Terminated {
            return Ok(SandboxTermination::AlreadyTerminated);
        }
        let control = Arc::new(DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        ));
        let lease_key = lease.lease_id().to_string();
        let authenticated_entry = self
            .prepared
            .lock()
            .await
            .get(&lease_key)
            .and_then(Clone::clone);
        if let Some(entry) = &authenticated_entry {
            let prepared = entry.lock().await;
            verify_lease_identity(lease, prepared.lease())?;
        }
        let candidates = self
            .sessions
            .lock()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut session_handle = None;
        for candidate in candidates {
            let session = candidate.lock().await;
            if session.handle.lease_id() == lease.lease_id() {
                session_handle = Some(session.handle.clone());
                break;
            }
        }
        let mut session_cancellation = if authenticated_entry.is_some() {
            session_handle.map(|handle| ProcessSessionCancellationGuard {
                pending: Some((self.clone(), handle, Arc::clone(&control))),
            })
        } else {
            None
        };
        let mut prepared_cancellation = if session_cancellation.is_none() {
            authenticated_entry.map(|entry| PreparedActivationCancellationGuard {
                pending: Some((self.clone(), entry, Arc::clone(&control))),
            })
        } else {
            None
        };
        let result = self
            .terminate_lease_with_control(lease, control.as_ref())
            .await;
        if let Some(guard) = session_cancellation.as_mut() {
            guard.disarm();
        }
        if let Some(guard) = prepared_cancellation.as_mut() {
            guard.disarm();
        }
        result
    }

    async fn reconcile(
        &self,
        request: ReconcileRequest,
    ) -> Result<ReconcileOutcome, SandboxRuntimeError> {
        self.reconcile_persisted(&request).await
    }

    async fn reconcile_startup(
        &self,
        request: zen_agent_domain::SandboxStartupReconcileRequest,
    ) -> Result<zen_agent_domain::SandboxStartupReconcileReport, SandboxRuntimeError> {
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        let result: Result<zen_agent_domain::SandboxStartupReconcileReport, SandboxRuntimeError> =
            async {
                let attestation = control.probe(&CapabilitySet::new([])).await?;
                let snapshots = DockerSnapshotStore::new(
                    self.service_root.clone(),
                    self.config.snapshot_max_entries,
                )?;
                let reconciliation = reconcile_docker_startup(
                    &request,
                    self.generation,
                    &self.service_instance,
                    &control,
                    &snapshots,
                )
                .await?;
                if request.sweep_unclaimed() {
                    self.complete_startup_reconciliation_with_filesystem(attestation, &reconciliation)?;
                }
                Ok(reconciliation.into_report())
            }
            .await;
        if let Err(error) = &result {
            self.breaker.open(error.detail());
        }
        result
    }

    async fn health(&self) -> BackendHealth {
        DockerSandboxRuntime::health(self)
    }
}

impl<T, E> DockerSandboxRuntime<T, E>
where
    T: DockerCliTransport,
    E: DockerActivationEnvironmentProvider,
{
    async fn prepared_entry(
        &self,
        lease: &SandboxLease,
    ) -> Result<Arc<tokio::sync::Mutex<DockerPreparedLease>>, SandboxRuntimeError> {
        self.prepared
            .lock()
            .await
            .get(&lease.lease_id().to_string())
            .and_then(Clone::clone)
            .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))
    }
}

fn verify_public_lease(
    public: &SandboxLease,
    internal: &SandboxLease,
) -> Result<(), SandboxRuntimeError> {
    verify_lease_identity(public, internal)?;
    if public.state() != internal.state() {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::LeaseStateInvalid,
        ));
    }
    Ok(())
}

// A cancelled activation can advance the internal lease before its caller copy
// is synchronized. Disposal still requires the complete authenticated identity;
// activation and output collection additionally require matching live state.
fn verify_lease_identity(
    public: &SandboxLease,
    internal: &SandboxLease,
) -> Result<(), SandboxRuntimeError> {
    if public.lease_id() != internal.lease_id()
        || public.backend() != internal.backend()
        || public.prepared_evidence() != internal.prepared_evidence()
    {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::LeaseStateInvalid,
        ));
    }
    Ok(())
}

fn quarantine_prepare_cleanup_failure(breaker: &DockerLocalBreaker, error: &SandboxRuntimeError) {
    if error.code() == SandboxErrorCode::TerminationFailed {
        breaker.open("docker prepare cleanup uncertain");
    }
}

fn quarantine_canary_cleanup_failure(breaker: &DockerLocalBreaker, error: &SandboxRuntimeError) {
    if error.code() == SandboxErrorCode::TerminationFailed {
        breaker.open("docker canary cleanup uncertain");
    }
}

fn docker_session_container_id(handle: &ProcessSessionHandle) -> Result<&str, SandboxRuntimeError> {
    handle
        .backend_identity()
        .strip_prefix("docker-container:v1:")
        .filter(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::TerminationFailed))
}

fn process_session_matches_prepared(
    handle: &ProcessSessionHandle,
    prepared: &DockerPreparedLease,
) -> bool {
    handle.lease_id() == prepared.lease().lease_id()
        && handle.execution_plan_digest()
            == prepared.lease().prepared_evidence().execution_plan_digest()
        && handle.request_digest()
            == prepared
                .lease()
                .prepared_evidence()
                .activation()
                .request_digest()
        && docker_session_container_id(handle)
            .is_ok_and(|container_id| container_id == prepared.container_id())
}

fn sync_public_activation_state(
    public: &mut SandboxLease,
    internal: &SandboxLease,
    mode: zen_agent_domain::ExecutionMode,
    request: &SandboxExecRequest,
) -> Result<(), SandboxRuntimeError> {
    if public.state() == internal.state() {
        return Ok(());
    }
    if public.state() != SandboxLeaseState::Prepared
        || !matches!(
            internal.state(),
            SandboxLeaseState::Starting
                | SandboxLeaseState::Running
                | SandboxLeaseState::Terminated
        )
    {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::LeaseStateInvalid,
        ));
    }
    public.authorize_activation(mode, request)?;
    if internal.state() == SandboxLeaseState::Running {
        public.mark_running()?;
    } else if internal.state() == SandboxLeaseState::Terminated {
        public.mark_terminated();
    }
    Ok(())
}

fn verify_service_root(policy: &mut DockerServiceRootPolicy) -> Result<(), SandboxRuntimeError> {
    let valid_identity = |value: &str| {
        !value.is_empty()
            && value.len() <= 256
            && value.trim() == value
            && value.chars().all(|character| !character.is_control())
    };
    if !policy.root.is_absolute()
        || !valid_identity(&policy.service_identity)
        || policy.allowed_write_principals.is_empty()
        || !policy
            .allowed_write_principals
            .iter()
            .all(|value| valid_identity(value))
        || !policy
            .allowed_write_principals
            .contains(&policy.service_identity)
    {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ));
    }
    let metadata = std::fs::symlink_metadata(&policy.root)
        .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ));
    }
    policy.root = std::fs::canonicalize(&policy.root)
        .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
    control::verify_service_path_chain(&policy.root, policy)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering};

    use async_trait::async_trait;
    use zen_agent_core::{
        DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
        DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPullPolicyProfile,
        NetworkProfile, WorkspaceMountProfile,
    };
    use zen_agent_sandbox_protocol::{ActivationMode, Frame, ProtocolLimits};

    use super::*;

    #[test]
    fn readonly_git_create_preserves_approved_pid_budget_without_allowing_children() {
        let fixture = prepare::test_support::prepared_process_session_fixture();
        let original = fixture.prepared.spec_input();
        let labels = original.labels();
        let closed = DockerPreparedSpecInput::new(
            labels["io.zen-agent.execution"].clone(),
            labels["io.zen-agent.lease"].clone(),
            SecurityDigest::parse(labels["io.zen-agent.owner"].clone()).unwrap(),
            SecurityDigest::parse(labels["io.zen-agent.nonce"].clone()).unwrap(),
            SecurityDigest::parse(labels["io.zen-agent.plan"].clone()).unwrap(),
            labels["io.zen-agent.generation"].parse().unwrap(),
            labels["io.zen-agent.service"].clone(),
            &fixture.snapshot_root,
            original.bundle_root(),
            original.control_root(),
            false,
        )
        .unwrap()
        .with_resource_limits(original.resource_limits().unwrap().clone())
        .unwrap();
        let profile = finalizer_profile(fixture._service.path().join("identity.json"));
        let config_root = fixture._service.path().join("docker-control-config");
        let ordinary = build_docker_create_invocation(&profile, &config_root, &closed).unwrap();
        assert!(ordinary.argv().contains(&"--pids-limit=3".to_owned()));
        let repository = fixture.snapshot_root.join("repository");
        std::fs::create_dir_all(repository.join(".git")).unwrap();
        let git = closed.with_readonly_git_repository(&repository).unwrap();
        assert!(!git.allow_children());
        assert_eq!(git.resource_limits().unwrap().pids(), 32);
        let create = build_docker_create_invocation(&profile, &config_root, &git).unwrap();
        assert_eq!(
            create
                .argv()
                .iter()
                .find(|arg| arg.starts_with("--pids-limit=")),
            Some(&"--pids-limit=32".to_owned()),
            "fixed Git queries must use the approved budget for init threads and the worker"
        );
        let mut wire: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/v0200-m2-docker-container-inspect-prepared.json"
        ))
        .unwrap();
        wire["Config"]["Labels"] = serde_json::to_value(git.labels()).unwrap();
        wire["HostConfig"]["PidsLimit"] = serde_json::json!(32);
        for mount in wire["Mounts"].as_array_mut().unwrap() {
            let path = match mount["Destination"].as_str().unwrap() {
                "/workspace" => git.workspace_root().to_path_buf(),
                "/.zen-bundle" => git.bundle_root().to_path_buf(),
                destination => git
                    .control_root()
                    .join(destination.rsplit('/').next().unwrap()),
            };
            mount["Source"] = serde_json::json!(spec::docker_bind_source(&path).unwrap());
        }
        let id = "e".repeat(64);
        verify_docker_prepared_inspect(&serde_json::to_vec(&wire).unwrap(), &id, &profile, &git)
            .unwrap();
        for wrong_limit in [3, 33] {
            wire["HostConfig"]["PidsLimit"] = serde_json::json!(wrong_limit);
            assert!(
                verify_docker_prepared_inspect(
                    &serde_json::to_vec(&wire).unwrap(),
                    &id,
                    &profile,
                    &git
                )
                .is_err(),
                "inspect must reject a PID budget different from the approved contract"
            );
        }
    }

    #[test]
    fn process_session_finalizer_binds_the_prepared_entry() {
        let bind =
            |handle: ProcessSessionHandle,
             attached: DockerAttachedSession,
             prepared: Arc<tokio::sync::Mutex<DockerPreparedLease>>| RuntimeSession {
                handle,
                attached,
                prepared,
            };
        let _ = bind;
    }

    struct FinalizerTransport;

    #[async_trait]
    impl DockerCliTransport for FinalizerTransport {
        async fn output(
            &self,
            _invocation: DockerInvocation,
        ) -> Result<DockerCommandOutput, DockerTransportError> {
            unreachable!("generic finalizer control bypasses the CLI transport")
        }

        async fn spawn_attached(
            &self,
            _invocation: DockerInvocation,
        ) -> Result<Box<dyn DockerAttachedProcess>, DockerTransportError> {
            unreachable!("fixture supplies an already-attached bridge")
        }
    }

    struct FinalizerEnvironment {
        identity: SecurityDigest,
    }

    #[async_trait]
    impl DockerActivationEnvironmentProvider for FinalizerEnvironment {
        fn identity_digest(&self) -> &SecurityDigest {
            &self.identity
        }

        async fn resolve(
            &self,
            policy: &EnvironmentPolicy,
            _expected_identity: &SecurityDigest,
        ) -> Result<ResolvedActivationEnvironment, SandboxRuntimeError> {
            ResolvedActivationEnvironment::new(policy, BTreeMap::new(), BTreeMap::new(), 1_024)
        }
    }

    struct FinalizerAttached {
        frames: VecDeque<Result<Frame, DockerTransportError>>,
        killed: Arc<AtomicBool>,
        block_on_empty: bool,
    }

    #[async_trait]
    impl DockerAttachedProcess for FinalizerAttached {
        async fn write_frame(
            &mut self,
            _frame: &Frame,
            _limits: ProtocolLimits,
        ) -> Result<(), DockerTransportError> {
            Ok(())
        }

        async fn read_frame(
            &mut self,
            _limits: ProtocolLimits,
        ) -> Result<Frame, DockerTransportError> {
            match self.frames.pop_front() {
                Some(frame) => frame,
                None if self.block_on_empty => std::future::pending().await,
                None => Err(DockerTransportError::ProtocolFailure),
            }
        }

        async fn wait(&mut self) -> Result<i32, DockerTransportError> {
            Ok(0)
        }

        async fn kill(&mut self) -> Result<(), DockerTransportError> {
            self.killed.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    struct FinalizerControl {
        events: std::sync::Mutex<Vec<&'static str>>,
        absent: AtomicBool,
        fail_remove: bool,
        fail_absence: bool,
    }

    struct PendingActivationControl {
        absent: AtomicBool,
    }

    #[async_trait]
    impl DockerLifecycleControl for PendingActivationControl {
        async fn revalidate(
            &self,
            _profile: &DockerSandboxProfileConfig,
            prepared: &DockerPreparedLease,
        ) -> Result<(), SandboxRuntimeError> {
            prepared.snapshot().revalidate()
        }

        async fn start(
            &self,
            _invocation: DockerInvocation,
        ) -> Result<Box<dyn DockerAttachedProcess>, SandboxRuntimeError> {
            std::future::pending().await
        }

        async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
            self.absent.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    #[async_trait]
    impl DockerRecoveryControl for PendingActivationControl {
        async fn observe(
            &self,
            _container_id: &str,
        ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
            unreachable!()
        }

        async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
            self.absent.store(true, Ordering::SeqCst);
            Ok(())
        }

        async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
            Ok(self.absent.load(Ordering::SeqCst))
        }

        async fn discover(&self, _service: &str) -> Result<Vec<String>, SandboxRuntimeError> {
            unreachable!()
        }

        async fn cleanup_local_artifacts(
            &self,
            _request: &ReconcileRequest,
        ) -> Result<(), SandboxRuntimeError> {
            unreachable!()
        }
    }

    #[async_trait]
    impl DockerRecoveryControl for FinalizerControl {
        async fn observe(
            &self,
            _container_id: &str,
        ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
            unreachable!()
        }

        async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
            self.events.lock().unwrap().push("remove");
            if self.fail_remove {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::TerminationFailed,
                ));
            }
            self.absent.store(true, Ordering::SeqCst);
            Ok(())
        }

        async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
            self.events.lock().unwrap().push("verify-absent");
            if self.fail_absence {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::ReconcileFailed,
                ));
            }
            Ok(self.absent.load(Ordering::SeqCst))
        }

        async fn discover(&self, _service: &str) -> Result<Vec<String>, SandboxRuntimeError> {
            unreachable!()
        }

        async fn cleanup_local_artifacts(
            &self,
            _request: &ReconcileRequest,
        ) -> Result<(), SandboxRuntimeError> {
            unreachable!()
        }
    }

    struct FinalizerHarness {
        runtime: DockerSandboxRuntime<FinalizerTransport, FinalizerEnvironment>,
        handle: ProcessSessionHandle,
        prepared: Arc<tokio::sync::Mutex<DockerPreparedLease>>,
        public_lease: SandboxLease,
        snapshot_root: PathBuf,
        killed: Arc<AtomicBool>,
        _source: tempfile::TempDir,
        _service: tempfile::TempDir,
    }

    async fn finalizer_harness() -> FinalizerHarness {
        finalizer_harness_with_blocked_reply(false).await
    }

    async fn finalizer_harness_with_blocked_reply(block_on_empty: bool) -> FinalizerHarness {
        let fixture = prepare::test_support::running_process_session_fixture();
        let mut public_lease =
            SandboxLease::prepared(fixture.prepared.lease().prepared_evidence().clone());
        public_lease
            .authorize_activation(
                zen_agent_domain::ExecutionMode::ProcessSession,
                &fixture.request,
            )
            .unwrap();
        public_lease.mark_running().unwrap();
        let prepared = Arc::new(tokio::sync::Mutex::new(fixture.prepared));
        let handle = {
            let prepared = prepared.lock().await;
            ProcessSessionHandle::from_running_lease(
                ProcessSessionId::parse("00000000-0000-4000-8000-000000000003").unwrap(),
                prepared.lease(),
                format!("docker-container:v1:{}", prepared.container_id()),
                time::OffsetDateTime::now_utc(),
                1_048_576,
                65_536,
            )
            .unwrap()
        };
        let killed = Arc::new(AtomicBool::new(false));
        let attached = DockerAttachedSession::start(
            Box::new(FinalizerAttached {
                frames: VecDeque::from([Ok(Frame::Ready {
                    pid: 42,
                    executable_identity: "fixture-executable".to_owned(),
                })]),
                killed: Arc::clone(&killed),
                block_on_empty,
            }),
            Frame::Activate {
                request_digest: fixture.request.request_digest().as_str().to_owned(),
                mode: ActivationMode::ProcessSession,
                argv: fixture.request.argv().to_vec(),
                working_directory: "/workspace/src".to_owned(),
                environment: BTreeMap::new(),
                max_output_bytes: 65_536,
                ttl_ms: Some(60_000),
                stdin: Vec::new(),
            },
            ProtocolLimits::new(64 * 1024, 1_048_576, 1_048_576, 65_536).unwrap(),
            65_536,
            std::time::Duration::from_secs(1),
        )
        .await
        .unwrap();
        let service_root = inspect_docker_service_root_policy(fixture._service.path()).unwrap();
        let identity = SecurityDigest::parse(format!("sha256:{}", "e".repeat(64))).unwrap();
        let breaker = DockerLocalBreaker::new();
        breaker
            .complete_startup(
                fixture.attestation.clone(),
                BTreeSet::new(),
                BTreeSet::new(),
                BTreeSet::new(),
            )
            .unwrap();
        let runtime = DockerSandboxRuntime {
            config: finalizer_profile(fixture._service.path().join("identity.json")),
            service_root,
            generation: BackendGeneration::new(7).unwrap(),
            environment_provider_digest: identity.clone(),
            transport: Arc::new(FinalizerTransport),
            environment_provider: Arc::new(FinalizerEnvironment { identity }),
            prepared: Arc::new(tokio::sync::Mutex::new(HashMap::from([(
                handle.lease_id().to_string(),
                Some(Arc::clone(&prepared)),
            )]))),
            sessions: Arc::new(tokio::sync::Mutex::new(HashMap::from([(
                handle.session_id().to_string(),
                Arc::new(tokio::sync::Mutex::new(RuntimeSession {
                    handle: handle.clone(),
                    attached,
                    prepared: Arc::clone(&prepared),
                })),
            )]))),
            completed_sessions: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            completed_leases: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            breaker: Arc::new(breaker),
            service_instance: "service-a".to_owned(),
        };
        FinalizerHarness {
            runtime,
            handle,
            prepared,
            public_lease,
            snapshot_root: fixture.snapshot_root,
            killed,
            _source: fixture._source,
            _service: fixture._service,
        }
    }

    fn finalizer_profile(metadata: PathBuf) -> DockerSandboxProfileConfig {
        DockerSandboxProfileConfig {
            enabled: true,
            image: format!("agentos/runner@sha256:{}", "a".repeat(64)),
            pull_policy: DockerPullPolicyProfile::Never,
            daemon: DockerDaemonProfile::LocalOnly,
            workspace_mount: WorkspaceMountProfile::Policy,
            read_only_rootfs: true,
            network: NetworkProfile::None,
            memory_mb: 512,
            cpu_millis: 1_000,
            pids_limit: 32,
            tmpfs_mb: 64,
            writable_layer_mb: 64,
            scratch_mb: 8,
            output_mb: 4,
            timeout_seconds: 120,
            max_input_bytes: 1_048_576,
            max_output_bytes: 65_536,
            cap_drop_all: true,
            no_new_privileges: true,
            run_as_non_root: true,
            control: DockerControlProfileConfig {
                cli_path: std::env::current_exe()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                cli_trust_root: std::env::current_exe()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                allowed_cli_owners: BTreeSet::from(["operator-owner".to_owned()]),
                allowed_cli_write_principals: BTreeSet::from(["operator-owner".to_owned()]),
                allowed_cli_versions: BTreeSet::from(["27.3.1".to_owned()]),
                cli_sha256: None,
                endpoint: "unix:///var/run/docker.sock".to_owned(),
                allowed_endpoint_owners: BTreeSet::from(["0:0:0660".to_owned()]),
                windows_pipe_servers: Vec::new(),
                control_timeout_seconds: 15,
            },
            image_identity: DockerImageIdentityProfileConfig {
                platform: "linux/amd64".to_owned(),
                index_digest: None,
                manifest_digest: format!("sha256:{}", "a".repeat(64)),
                config_digest: format!("sha256:{}", "c".repeat(64)),
                metadata_path: metadata.to_string_lossy().into_owned(),
                metadata_sha256: "d".repeat(64),
            },
            container_identity: DockerContainerIdentityProfileConfig {
                uid: 65_532,
                gid: 65_532,
            },
            inode_limits: DockerInodeLimitProfileConfig {
                tmpfs: 4_096,
                scratch: 2_048,
                output: 1_024,
            },
            snapshot_max_entries: 10_000,
        }
    }

    #[tokio::test]
    async fn process_session_finalizer_terminates_bridge_lease_snapshot_and_registries() {
        let harness = finalizer_harness().await;
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        };

        let outcome = harness
            .runtime
            .finalize_process_session_with_control(&harness.handle, &control)
            .await
            .unwrap();

        assert_eq!(outcome, SandboxTermination::Terminated);
        assert!(harness.killed.load(Ordering::SeqCst));
        assert_eq!(
            *control.events.lock().unwrap(),
            ["verify-absent", "remove", "verify-absent"]
        );
        assert!(!harness.snapshot_root.exists());
        assert_eq!(
            harness.prepared.lock().await.lease().state(),
            SandboxLeaseState::Terminated
        );
        assert!(harness.runtime.sessions.lock().await.is_empty());
        assert!(harness.runtime.prepared.lock().await.is_empty());
        assert_eq!(
            zen_agent_ports::SandboxRuntimePort::exchange(
                &harness.runtime,
                &harness.handle,
                BoundedStdioExchange::new(Vec::new(), 100, 65_536).unwrap(),
            )
            .await
            .unwrap_err()
            .code(),
            SandboxErrorCode::SessionExpired
        );
        assert_eq!(
            harness
                .runtime
                .finalize_process_session_with_control(&harness.handle, &control)
                .await
                .unwrap(),
            SandboxTermination::AlreadyTerminated
        );
    }

    #[tokio::test]
    async fn process_session_finalizer_rejects_a_mismatched_handle_without_cleanup() {
        let harness = finalizer_harness().await;
        let mismatched = ProcessSessionHandle::from_running_lease(
            ProcessSessionId::parse(harness.handle.session_id().to_string().as_str()).unwrap(),
            &harness.public_lease,
            format!("docker-container:v1:{}", "b".repeat(64)),
            harness.handle.created_at(),
            1_048_576,
            65_536,
        )
        .unwrap();
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        };

        let error = harness
            .runtime
            .finalize_process_session_with_control(&mismatched, &control)
            .await
            .unwrap_err();

        assert_eq!(error.code(), SandboxErrorCode::SessionExpired);
        assert!(control.events.lock().unwrap().is_empty());
        assert!(harness.snapshot_root.exists());
        assert_eq!(
            harness.prepared.lock().await.lease().state(),
            SandboxLeaseState::Running
        );
        assert_eq!(harness.runtime.sessions.lock().await.len(), 1);
        assert_eq!(harness.runtime.prepared.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn process_session_finalizer_rejects_unknown_handle_after_completion() {
        let harness = finalizer_harness().await;
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        };
        harness
            .runtime
            .finalize_process_session_with_control(&harness.handle, &control)
            .await
            .unwrap();
        let unknown = ProcessSessionHandle::from_running_lease(
            ProcessSessionId::parse(harness.handle.session_id().to_string().as_str()).unwrap(),
            &harness.public_lease,
            format!("docker-container:v1:{}", "b".repeat(64)),
            harness.handle.created_at(),
            1_048_576,
            65_536,
        )
        .unwrap();

        let error = harness
            .runtime
            .finalize_process_session_with_control(&unknown, &control)
            .await
            .unwrap_err();

        assert_eq!(error.code(), SandboxErrorCode::SessionExpired);
    }

    #[tokio::test]
    async fn process_session_finalizer_rejects_a_detached_prepared_registry_entry() {
        let harness = finalizer_harness().await;
        let replacement = prepare::test_support::running_process_session_fixture();
        let replacement_entry = Arc::new(tokio::sync::Mutex::new(replacement.prepared));
        harness.runtime.prepared.lock().await.insert(
            harness.handle.lease_id().to_string(),
            Some(Arc::clone(&replacement_entry)),
        );
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        };

        let error = harness
            .runtime
            .finalize_process_session_with_control(&harness.handle, &control)
            .await
            .unwrap_err();

        assert_eq!(error.code(), SandboxErrorCode::SessionExpired);
        assert!(control.events.lock().unwrap().is_empty());
        assert!(harness.snapshot_root.exists());
        assert!(replacement.snapshot_root.exists());
    }

    #[tokio::test]
    async fn process_session_finalizer_rejects_completed_handle_when_lease_key_is_reused() {
        let harness = finalizer_harness().await;
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        };
        harness
            .runtime
            .finalize_process_session_with_control(&harness.handle, &control)
            .await
            .unwrap();
        let replacement = prepare::test_support::prepared_process_session_fixture();
        harness.runtime.prepared.lock().await.insert(
            harness.handle.lease_id().to_string(),
            Some(Arc::new(tokio::sync::Mutex::new(replacement.prepared))),
        );

        let error = harness
            .runtime
            .finalize_process_session_with_control(&harness.handle, &control)
            .await
            .unwrap_err();

        assert_eq!(error.code(), SandboxErrorCode::SessionExpired);
        assert!(replacement.snapshot_root.exists());
    }

    #[tokio::test]
    async fn process_session_finalizer_retains_reconciliation_state_on_cleanup_failure() {
        let harness = finalizer_harness().await;
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: true,
            fail_absence: false,
        };

        let error = harness
            .runtime
            .finalize_process_session_with_control(&harness.handle, &control)
            .await
            .unwrap_err();

        assert_eq!(error.code(), SandboxErrorCode::TerminationFailed);
        assert!(!harness.runtime.health().is_ready());
        assert!(harness.snapshot_root.exists());
        assert_eq!(
            harness.prepared.lock().await.lease().state(),
            SandboxLeaseState::Running
        );
        assert_eq!(harness.runtime.sessions.lock().await.len(), 1);
        assert_eq!(harness.runtime.prepared.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn process_session_finalizer_retains_reconciliation_state_when_absence_is_unproven() {
        let harness = finalizer_harness().await;
        let control = Arc::new(FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: true,
        });

        let error = harness
            .runtime
            .exchange_process_session_with_control(
                &harness.handle,
                BoundedStdioExchange::new(Vec::new(), 100, 65_537).unwrap(),
                Arc::clone(&control),
            )
            .await
            .unwrap_err();

        assert_eq!(error.code(), SandboxErrorCode::TerminationFailed);
        assert_eq!(*control.events.lock().unwrap(), ["verify-absent"]);
        assert!(!harness.runtime.health().is_ready());
        assert!(harness.snapshot_root.exists());
        assert_eq!(
            harness.prepared.lock().await.lease().state(),
            SandboxLeaseState::Running
        );
        assert_eq!(harness.runtime.sessions.lock().await.len(), 1);
        assert_eq!(harness.runtime.prepared.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn process_session_finalizer_allows_public_lease_to_observe_idempotent_termination() {
        let mut harness = finalizer_harness().await;
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        };
        harness
            .runtime
            .finalize_process_session_with_control(&harness.handle, &control)
            .await
            .unwrap();

        let outcome = zen_agent_ports::SandboxRuntimePort::terminate(
            &harness.runtime,
            &mut harness.public_lease,
        )
        .await
        .unwrap();

        assert_eq!(outcome, SandboxTermination::AlreadyTerminated);
        assert_eq!(harness.public_lease.state(), SandboxLeaseState::Terminated);
    }

    async fn assert_automatic_finalization(
        harness: &FinalizerHarness,
        control: Arc<FinalizerControl>,
        request: BoundedStdioExchange,
        expected: SandboxErrorCode,
    ) {
        let error = harness
            .runtime
            .exchange_process_session_with_control(&harness.handle, request, control)
            .await
            .unwrap_err();
        assert_eq!(error.code(), expected);
        assert!(harness.killed.load(Ordering::SeqCst));
        assert!(!harness.snapshot_root.exists());
        assert_eq!(
            harness.prepared.lock().await.lease().state(),
            SandboxLeaseState::Terminated
        );
        assert!(harness.runtime.sessions.lock().await.is_empty());
        assert!(harness.runtime.prepared.lock().await.is_empty());
    }

    #[tokio::test]
    async fn process_session_finalizer_runs_after_exchange_limit_rejection() {
        let harness = finalizer_harness().await;
        let control = Arc::new(FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        });

        assert_automatic_finalization(
            &harness,
            control,
            BoundedStdioExchange::new(Vec::new(), 100, 65_537).unwrap(),
            SandboxErrorCode::OutputLimitExceeded,
        )
        .await;
    }

    #[tokio::test]
    async fn process_session_finalizer_cleanup_failure_overrides_exchange_error() {
        let harness = finalizer_harness().await;
        let control = Arc::new(FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: true,
            fail_absence: false,
        });

        let error = harness
            .runtime
            .exchange_process_session_with_control(
                &harness.handle,
                BoundedStdioExchange::new(Vec::new(), 100, 65_537).unwrap(),
                control,
            )
            .await
            .unwrap_err();

        assert_eq!(error.code(), SandboxErrorCode::TerminationFailed);
        assert!(!harness.runtime.health().is_ready());
        assert!(harness.snapshot_root.exists());
        assert_eq!(harness.runtime.sessions.lock().await.len(), 1);
        assert_eq!(harness.runtime.prepared.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn process_session_finalizer_runs_after_attached_protocol_failure() {
        let harness = finalizer_harness().await;
        let control = Arc::new(FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        });

        assert_automatic_finalization(
            &harness,
            control,
            BoundedStdioExchange::new(Vec::new(), 100, 65_536).unwrap(),
            SandboxErrorCode::SessionExpired,
        )
        .await;
    }

    #[tokio::test]
    async fn process_session_finalizer_cleans_a_cancelled_exchange() {
        let harness = finalizer_harness_with_blocked_reply(true).await;
        let control = Arc::new(FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        });
        let mut exchange = Box::pin(harness.runtime.exchange_process_session_with_control(
            &harness.handle,
            BoundedStdioExchange::new(Vec::new(), 10_000, 65_536).unwrap(),
            control,
        ));
        tokio::select! {
            _ = &mut exchange => panic!("blocked reply unexpectedly completed"),
            _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {},
        }
        drop(exchange);

        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while harness.snapshot_root.exists() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("cancelled exchange did not run cleanup");
        assert!(harness.killed.load(Ordering::SeqCst));
        assert_eq!(harness.runtime.sessions.lock().await.len(), 0);
    }

    #[tokio::test]
    async fn process_session_finalizer_cleans_a_cancelled_activation() {
        let harness = finalizer_harness().await;
        let fixture = prepare::test_support::prepared_process_session_fixture();
        let entry = Arc::new(tokio::sync::Mutex::new(fixture.prepared));
        harness.runtime.sessions.lock().await.clear();
        harness.runtime.prepared.lock().await.insert(
            harness.handle.lease_id().to_string(),
            Some(Arc::clone(&entry)),
        );
        let mut lease =
            SandboxLease::prepared(entry.lock().await.lease().prepared_evidence().clone());
        let control = Arc::new(PendingActivationControl {
            absent: AtomicBool::new(false),
        });
        let mut activation = Box::pin(
            harness
                .runtime
                .activate_prepared_process_session_with_control(
                    Arc::clone(&entry),
                    fixture.request,
                    control,
                ),
        );
        tokio::select! {
            _ = &mut activation => panic!("blocked start unexpectedly completed"),
            _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {},
        }
        drop(activation);

        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while fixture.snapshot_root.exists() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("cancelled activation did not run cleanup");
        assert_eq!(
            entry.lock().await.lease().state(),
            SandboxLeaseState::Terminated
        );
        assert!(harness.runtime.prepared.lock().await.is_empty());
        assert_eq!(
            harness
                .runtime
                .terminate_lease_with_control(
                    &mut lease,
                    &PendingActivationControl {
                        absent: AtomicBool::new(true),
                    }
                )
                .await
                .unwrap(),
            SandboxTermination::AlreadyTerminated
        );
        assert_eq!(lease.state(), SandboxLeaseState::Terminated);
    }

    #[tokio::test]
    async fn process_session_finalizer_runs_after_ttl_expiry() {
        let mut harness = finalizer_harness().await;
        let expired = ProcessSessionHandle::from_running_lease(
            ProcessSessionId::parse(harness.handle.session_id().to_string().as_str()).unwrap(),
            &harness.public_lease,
            harness.handle.backend_identity().to_owned(),
            time::OffsetDateTime::now_utc() - time::Duration::seconds(61),
            1_048_576,
            65_536,
        )
        .unwrap();
        harness.handle = expired.clone();
        harness
            .runtime
            .sessions
            .lock()
            .await
            .get(harness.handle.session_id().to_string().as_str())
            .unwrap()
            .lock()
            .await
            .handle = expired;
        let control = Arc::new(FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        });

        assert_automatic_finalization(
            &harness,
            control,
            BoundedStdioExchange::new(Vec::new(), 100, 65_536).unwrap(),
            SandboxErrorCode::SessionExpired,
        )
        .await;
    }

    #[tokio::test]
    async fn process_session_finalizer_handles_explicit_lease_termination() {
        let mut harness = finalizer_harness().await;
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        };

        let outcome = harness
            .runtime
            .terminate_lease_with_control(&mut harness.public_lease, &control)
            .await
            .unwrap();

        assert_eq!(outcome, SandboxTermination::Terminated);
        assert_eq!(harness.public_lease.state(), SandboxLeaseState::Terminated);
        assert!(harness.killed.load(Ordering::SeqCst));
        assert!(!harness.snapshot_root.exists());
        assert!(harness.runtime.sessions.lock().await.is_empty());
        assert!(harness.runtime.prepared.lock().await.is_empty());
        assert_eq!(
            harness
                .runtime
                .terminate_lease_with_control(&mut harness.public_lease, &control)
                .await
                .unwrap(),
            SandboxTermination::AlreadyTerminated
        );
    }

    #[tokio::test]
    async fn lease_termination_cleans_unsynchronized_activation_states() {
        for running in [false, true] {
            let harness = finalizer_harness().await;
            harness.runtime.sessions.lock().await.clear();
            let mut fixture = prepare::test_support::prepared_process_session_fixture();
            let mut public =
                SandboxLease::prepared(fixture.prepared.lease().prepared_evidence().clone());
            fixture
                .prepared
                .lease_mut()
                .authorize_activation(
                    zen_agent_domain::ExecutionMode::ProcessSession,
                    &fixture.request,
                )
                .unwrap();
            if running {
                fixture.prepared.lease_mut().mark_running().unwrap();
            }
            // Dropping an activation future skips synchronization back to the caller.
            assert_eq!(public.state(), SandboxLeaseState::Prepared);
            assert_eq!(
                verify_public_lease(&public, fixture.prepared.lease())
                    .unwrap_err()
                    .code(),
                SandboxErrorCode::LeaseStateInvalid
            );
            let entry = Arc::new(tokio::sync::Mutex::new(fixture.prepared));
            harness
                .runtime
                .prepared
                .lock()
                .await
                .insert(public.lease_id().to_string(), Some(Arc::clone(&entry)));
            let control = FinalizerControl {
                events: std::sync::Mutex::new(Vec::new()),
                absent: AtomicBool::new(false),
                fail_remove: false,
                fail_absence: false,
            };

            let outcome = harness
                .runtime
                .terminate_lease_with_control(&mut public, &control)
                .await
                .expect("authenticated cleanup must accept a stale activation state");

            assert_eq!(outcome, SandboxTermination::Terminated);
            assert_eq!(public.state(), SandboxLeaseState::Terminated);
            assert_eq!(
                entry.lock().await.lease().state(),
                SandboxLeaseState::Terminated
            );
            assert_eq!(
                *control.events.lock().unwrap(),
                ["verify-absent", "remove", "verify-absent"]
            );
            assert!(!fixture.snapshot_root.exists());
            assert!(harness.runtime.prepared.lock().await.is_empty());
        }
    }

    #[tokio::test]
    async fn lease_termination_rejects_mismatched_evidence_before_cleanup() {
        let mut harness = finalizer_harness().await;
        harness.runtime.sessions.lock().await.clear();
        let fixture = prepare::test_support::prepared_process_session_fixture();
        assert_eq!(
            harness.public_lease.lease_id(),
            fixture.prepared.lease().lease_id()
        );
        assert_ne!(
            harness.public_lease.prepared_evidence(),
            fixture.prepared.lease().prepared_evidence()
        );
        let entry = Arc::new(tokio::sync::Mutex::new(fixture.prepared));
        harness
            .runtime
            .prepared
            .lock()
            .await
            .insert(harness.public_lease.lease_id().to_string(), Some(entry));
        let control = FinalizerControl {
            events: std::sync::Mutex::new(Vec::new()),
            absent: AtomicBool::new(false),
            fail_remove: false,
            fail_absence: false,
        };

        let error = harness
            .runtime
            .terminate_lease_with_control(&mut harness.public_lease, &control)
            .await
            .unwrap_err();

        assert_eq!(error.code(), SandboxErrorCode::LeaseStateInvalid);
        assert!(control.events.lock().unwrap().is_empty());
        assert!(fixture.snapshot_root.exists());
        assert_eq!(harness.runtime.prepared.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn process_session_finalizer_rejects_direct_prepared_termination_of_active_session() {
        let harness = finalizer_harness().await;
        let mut prepared = harness.prepared.lock().await;
        let error = harness
            .runtime
            .terminate_prepared(&mut prepared)
            .await
            .unwrap_err();
        assert_eq!(error.code(), SandboxErrorCode::LeaseStateInvalid);
        assert!(harness.snapshot_root.exists());
        assert!(!harness.killed.load(Ordering::SeqCst));
    }

    #[test]
    fn process_session_finalizer_syncs_cleaned_activation_to_public_lease() {
        let fixture = prepare::test_support::running_process_session_fixture();
        let request = fixture.request;
        let mut public =
            SandboxLease::prepared(fixture.prepared.lease().prepared_evidence().clone());
        let mut internal = fixture.prepared;
        internal.lease_mut().mark_terminated();

        sync_public_activation_state(
            &mut public,
            internal.lease(),
            zen_agent_domain::ExecutionMode::ProcessSession,
            &request,
        )
        .unwrap();

        assert_eq!(public.state(), SandboxLeaseState::Terminated);
    }

    fn attestation() -> SandboxAttestation {
        SandboxAttestation::new(
            BackendKind::Docker,
            "docker-27.3.1".to_owned(),
            zen_agent_domain::CapabilitySet::new([]),
            None,
            BackendGeneration::new(7).unwrap(),
            Vec::new(),
        )
        .unwrap()
    }

    #[test]
    fn prepare_cleanup_failure_opens_breaker_until_successful_reconciliation() {
        let breaker = DockerLocalBreaker::new();
        breaker
            .complete_startup(
                attestation(),
                BTreeSet::new(),
                BTreeSet::new(),
                BTreeSet::new(),
            )
            .unwrap();
        assert!(breaker.is_ready());

        quarantine_prepare_cleanup_failure(
            &breaker,
            &SandboxRuntimeError::from_code(SandboxErrorCode::TerminationFailed),
        );
        assert!(!breaker.is_ready());

        breaker
            .complete_startup(
                attestation(),
                BTreeSet::new(),
                BTreeSet::new(),
                BTreeSet::new(),
            )
            .unwrap();
        assert!(breaker.is_ready());
    }

    #[test]
    fn canary_cleanup_failure_opens_breaker() {
        let breaker = DockerLocalBreaker::new();
        breaker
            .complete_startup(
                attestation(),
                BTreeSet::new(),
                BTreeSet::new(),
                BTreeSet::new(),
            )
            .unwrap();

        quarantine_canary_cleanup_failure(
            &breaker,
            &SandboxRuntimeError::from_code(SandboxErrorCode::TerminationFailed),
        );

        assert!(!breaker.is_ready());
    }
}
