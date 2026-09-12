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
    EnvironmentPolicy, ProcessSessionHandle, ProcessSessionId, ReconcileOutcome, ReconcileRequest,
    SandboxAttestation, SandboxErrorCode, SandboxExecRequest, SandboxExecResult,
    SandboxExecutionPlan, SandboxLease, SandboxLeaseState, SandboxPrepareRequest,
    SandboxProbeRequest, SandboxRuntimeError, SandboxTermination, SecurityDigest,
};
use zen_agent_sandbox_protocol::{Frame, ProtocolLimits};

pub mod control;
pub mod inspect;
pub mod lifecycle;
pub mod prepare;
pub mod snapshot;
pub mod spec;
pub use control::{
    build_docker_invocation, create_verified_docker_canary, docker_adapter_supported_controls,
    docker_container_is_absent, parse_docker_canary_identity, parse_docker_image_identity,
    parse_docker_info_storage_driver, parse_docker_version_identity,
    reject_hostile_docker_environment, verify_cli_file_identity, verify_local_endpoint_identity,
    DockerCanaryControl, DockerCanaryIdentity, DockerControlPlane, DockerImageIdentity,
    DockerOperation, DockerVersionIdentity, ProcessDockerCliTransport,
};
pub use inspect::verify_docker_prepared_inspect;
pub use lifecycle::{
    activate_prepared_docker_one_shot, activate_prepared_docker_process_session,
    build_docker_start_invocation, collect_successful_docker_lease, drive_one_shot_attached,
    parse_docker_create_discovery_ids, parse_docker_discovery_ids,
    parse_docker_reconcile_observation, reconcile_docker_artifact,
    terminate_attached_docker_session, terminate_prepared_docker_lease, DockerArtifactState,
    DockerAttachedSession, DockerLifecycleControl, DockerLocalBreaker, DockerOneShotProtocol,
    DockerProcessSessionProtocol, DockerReconcileObservation, DockerRecoveryControl,
    DockerSuccessfulOutputControl,
};
pub use prepare::{prepare_stopped_docker_container, DockerPrepareControl, DockerPreparedLease};
pub use snapshot::{
    inspect_docker_service_root_policy, DockerControlMount, DockerOutputCandidate,
    DockerOutputLimits, DockerSealedSnapshot, DockerSnapshotRequest, DockerSnapshotStore,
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

pub struct DockerSandboxRuntime<T, E> {
    config: DockerSandboxProfileConfig,
    service_root: DockerServiceRootPolicy,
    generation: BackendGeneration,
    environment_provider_digest: SecurityDigest,
    transport: Arc<T>,
    environment_provider: Arc<E>,
    prepared:
        tokio::sync::Mutex<HashMap<String, Option<Arc<tokio::sync::Mutex<DockerPreparedLease>>>>>,
    sessions: tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<RuntimeSession>>>>,
    breaker: DockerLocalBreaker,
    service_instance: String,
}

struct RuntimeSession {
    handle: ProcessSessionHandle,
    attached: DockerAttachedSession,
}

impl<T, E> DockerSandboxRuntime<T, E>
where
    T: DockerCliTransport,
    E: DockerActivationEnvironmentProvider,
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
            prepared: tokio::sync::Mutex::new(HashMap::new()),
            sessions: tokio::sync::Mutex::new(HashMap::new()),
            breaker: DockerLocalBreaker::new(),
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
        let snapshot = snapshot_store.seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )?;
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

    pub async fn activate_prepared_process_session(
        &self,
        prepared: &mut DockerPreparedLease,
        request: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        self.require_admission_ready()?;
        let max_reply_bytes = request.max_output_bytes();
        let max_exchange_bytes = prepared.max_input_bytes().min(1024 * 1024);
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
        let attached = activate_prepared_docker_process_session(
            &self.config,
            &self.service_root.root.join("docker-control-config"),
            prepared,
            request,
            environment,
            &control,
        )
        .await
        .map_err(|error| {
            if matches!(
                error.code(),
                SandboxErrorCode::StartAmbiguous | SandboxErrorCode::TerminationFailed
            ) {
                self.breaker
                    .open("process-session activation outcome uncertain");
            }
            error
        })?;
        let handle = ProcessSessionHandle::from_running_lease(
            ProcessSessionId::new(),
            prepared.lease(),
            format!("docker-container:v1:{}", prepared.container_id()),
            time::OffsetDateTime::now_utc(),
            max_exchange_bytes,
            max_reply_bytes,
        )?;
        let key = handle.session_id().to_string();
        let entry = Arc::new(tokio::sync::Mutex::new(RuntimeSession {
            handle: handle.clone(),
            attached,
        }));
        if self.sessions.lock().await.insert(key, entry).is_some() {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::LeaseStateInvalid,
            ));
        }
        Ok(handle)
    }

    pub async fn exchange_process_session(
        &self,
        handle: &ProcessSessionHandle,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        let key = handle.session_id().to_string();
        let entry = self
            .sessions
            .lock()
            .await
            .get(&key)
            .cloned()
            .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::SessionExpired))?;
        let result = {
            let mut entry = entry.lock().await;
            if &entry.handle != handle {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::SessionExpired,
                ));
            }
            if let Err(error) = handle.allows_exchange(&request, time::OffsetDateTime::now_utc()) {
                drop(entry);
                self.terminate_process_session(handle).await?;
                return Err(error);
            }
            entry.attached.exchange(request).await
        };
        if result.is_err() {
            self.terminate_process_session(handle).await?;
        }
        result
    }

    pub async fn terminate_process_session(
        &self,
        handle: &ProcessSessionHandle,
    ) -> Result<(), SandboxRuntimeError> {
        let key = handle.session_id().to_string();
        let Some(entry) = self.sessions.lock().await.get(&key).cloned() else {
            return Ok(());
        };
        let mut entry = entry.lock().await;
        if &entry.handle != handle {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::SessionExpired,
            ));
        }
        let container_id = docker_session_container_id(handle)?;
        let control = DockerControlPlane::new(
            self.config.clone(),
            self.service_root.clone(),
            self.service_instance.clone(),
            self.generation,
            self.environment_provider_digest.clone(),
            Arc::clone(&self.transport),
        );
        if let Err(error) =
            terminate_attached_docker_session(&mut entry.attached, container_id, &control).await
        {
            self.breaker.open(error.detail());
            return Err(error);
        }
        drop(entry);
        self.sessions.lock().await.remove(&key);
        Ok(())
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
            .iter()
            .map(|(key, entry)| (key.clone(), Arc::clone(entry)))
            .collect::<Vec<_>>();
        let mut closed = Vec::new();
        for (key, entry) in candidates {
            let mut entry = entry.lock().await;
            if entry.handle.lease_id().to_string() == lease_id {
                entry.attached.terminate().await;
                closed.push(key);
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
            Ok(outcome) => {
                let mut sessions = self.sessions.lock().await;
                for key in closed {
                    sessions.remove(&key);
                }
                Ok(outcome)
            }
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
}

#[async_trait]
impl<T, E> zen_agent_ports::SandboxRuntimePort for DockerSandboxRuntime<T, E>
where
    T: DockerCliTransport,
    E: DockerActivationEnvironmentProvider,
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

    async fn activate_process_session(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        let entry = self.prepared_entry(lease).await?;
        let mut prepared = entry.lock().await;
        verify_public_lease(lease, prepared.lease())?;
        let session = self
            .activate_prepared_process_session(&mut prepared, request.clone())
            .await;
        sync_public_activation_state(
            lease,
            prepared.lease(),
            zen_agent_domain::ExecutionMode::ProcessSession,
            &request,
        )?;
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
        let key = lease.lease_id().to_string();
        let entry = self.prepared_entry(lease).await?;
        let mut prepared = entry.lock().await;
        verify_public_lease(lease, prepared.lease())?;
        let outcome = self.terminate_prepared(&mut prepared).await?;
        lease.mark_terminated();
        drop(prepared);
        self.prepared.lock().await.remove(&key);
        Ok(outcome)
    }

    async fn reconcile(
        &self,
        request: ReconcileRequest,
    ) -> Result<ReconcileOutcome, SandboxRuntimeError> {
        self.reconcile_persisted(&request).await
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
    if public.lease_id() != internal.lease_id()
        || public.backend() != internal.backend()
        || public.state() != internal.state()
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
            SandboxLeaseState::Starting | SandboxLeaseState::Running
        )
    {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::LeaseStateInvalid,
        ));
    }
    public.authorize_activation(mode, request)?;
    if internal.state() == SandboxLeaseState::Running {
        public.mark_running()?;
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
    use super::*;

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
