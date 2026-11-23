use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zen_agent_core::DockerSandboxProfileConfig;
use zen_agent_domain::{
    BackendGeneration, BackendHealth, BackendKind, BoundedStdioExchange, BoundedStdioReply,
    ExecutionIdentity, ExecutionMode, ReconcileOutcome, ReconcileRequest, SandboxAttestation,
    SandboxErrorCode, SandboxExecRequest, SandboxExecResult, SandboxLeaseId, SandboxRuntimeError,
    SandboxStartupReconcileReport, SandboxStartupReconcileRequest, SandboxTermination,
    SecurityDigest, StartupClaimDisposition, StartupClaimOutcome,
};
use zen_agent_sandbox_protocol::{ActivationMode, Frame, ProtocolLimits};

use super::{
    control, DockerAttachedProcess, DockerInvocation, DockerOutputCandidate, DockerPreparedLease,
    DockerSnapshotStore, DockerTransportError,
};

#[async_trait]
pub trait DockerLifecycleControl: Send + Sync {
    async fn revalidate(
        &self,
        profile: &DockerSandboxProfileConfig,
        prepared: &DockerPreparedLease,
    ) -> Result<(), SandboxRuntimeError>;

    async fn start(
        &self,
        invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, SandboxRuntimeError>;

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerArtifactState {
    Prepared,
    Running,
    Exited,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerReconcileObservation {
    container_id: String,
    state: DockerArtifactState,
    labels: BTreeMap<String, String>,
}

impl DockerReconcileObservation {
    pub fn new(
        container_id: String,
        state: DockerArtifactState,
        labels: BTreeMap<String, String>,
    ) -> Result<Self, SandboxRuntimeError> {
        if !valid_container_id(&container_id)
            || labels.is_empty()
            || labels.len() > 32
            || labels.iter().any(|(key, value)| {
                key.is_empty()
                    || key.len() > 128
                    || value.is_empty()
                    || value.len() > 256
                    || key.chars().any(char::is_control)
                    || value.chars().any(char::is_control)
            })
        {
            return Err(reconcile_failed());
        }
        Ok(Self {
            container_id,
            state,
            labels,
        })
    }

    pub const fn state(&self) -> DockerArtifactState {
        self.state
    }

    pub fn container_id(&self) -> &str {
        &self.container_id
    }

    pub fn labels(&self) -> &BTreeMap<String, String> {
        &self.labels
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconcileInspectWire {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "State")]
    state: ReconcileStateWire,
    #[serde(rename = "Config")]
    config: ReconcileConfigWire,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconcileStateWire {
    #[serde(rename = "Status")]
    status: String,
    #[serde(rename = "Running")]
    running: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconcileConfigWire {
    #[serde(rename = "Labels")]
    labels: BTreeMap<String, String>,
}

pub fn parse_docker_reconcile_observation(
    bytes: &[u8],
) -> Result<DockerReconcileObservation, SandboxRuntimeError> {
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err(reconcile_failed());
    }
    let wire: ReconcileInspectWire =
        serde_json::from_slice(bytes).map_err(|_| reconcile_failed())?;
    let state = match (wire.state.status.as_str(), wire.state.running) {
        ("created", false) => DockerArtifactState::Prepared,
        ("running", true) => DockerArtifactState::Running,
        ("exited" | "dead", false) => DockerArtifactState::Exited,
        _ => return Err(reconcile_failed()),
    };
    DockerReconcileObservation::new(wire.id, state, wire.config.labels)
}

pub fn parse_docker_discovery_ids(bytes: &[u8]) -> Result<Vec<String>, SandboxRuntimeError> {
    parse_docker_discovery_ids_with_limit(bytes, 4096)
}

pub fn parse_docker_create_discovery_ids(bytes: &[u8]) -> Result<Vec<String>, SandboxRuntimeError> {
    parse_docker_discovery_ids_with_limit(bytes, 16)
}

fn parse_docker_discovery_ids_with_limit(
    bytes: &[u8],
    max_ids: usize,
) -> Result<Vec<String>, SandboxRuntimeError> {
    if bytes.len() > 1024 * 1024 {
        return Err(reconcile_failed());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| reconcile_failed())?;
    let mut ids = Vec::new();
    let mut unique = BTreeSet::new();
    for line in text.lines() {
        let id = line.trim_end_matches('\r');
        if ids.len() == max_ids || !valid_container_id(id) || !unique.insert(id.to_owned()) {
            return Err(reconcile_failed());
        }
        ids.push(id.to_owned());
    }
    ids.sort();
    Ok(ids)
}

#[async_trait]
pub trait DockerRecoveryControl: Send + Sync {
    async fn observe(
        &self,
        container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError>;

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError>;

    async fn verify_absent(&self, container_id: &str) -> Result<bool, SandboxRuntimeError>;

    async fn discover(&self, service_instance: &str) -> Result<Vec<String>, SandboxRuntimeError>;

    async fn cleanup_local_artifacts(
        &self,
        request: &ReconcileRequest,
    ) -> Result<(), SandboxRuntimeError>;
}

#[async_trait]
pub trait DockerSuccessfulOutputControl: Send + Sync {
    async fn copy_output(&self, container_id: &str) -> Result<Vec<u8>, SandboxRuntimeError>;

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError>;

    async fn verify_absent(&self, container_id: &str) -> Result<bool, SandboxRuntimeError>;
}

pub async fn reconcile_docker_artifact<C: DockerRecoveryControl>(
    request: &ReconcileRequest,
    expected_generation: BackendGeneration,
    service_instance: &str,
    control: &C,
) -> Result<ReconcileOutcome, SandboxRuntimeError> {
    if request.backend() != BackendKind::Docker || !valid_service_instance(service_instance) {
        return Err(reconcile_failed());
    }
    if request.backend_generation() != expected_generation {
        return Ok(ReconcileOutcome::IdentityMismatch);
    }
    let container_id = request
        .artifact_identity()
        .as_str()
        .strip_prefix("docker-container:v1:")
        .filter(|value| valid_container_id(value))
        .ok_or_else(reconcile_failed)?;
    let observation = control
        .observe(container_id)
        .await
        .map_err(|_| reconcile_failed())?;
    let Some(observation) = observation else {
        control
            .cleanup_local_artifacts(request)
            .await
            .map_err(|_| reconcile_failed())?;
        return Ok(ReconcileOutcome::NotFound);
    };
    if !observation_matches(&observation, request, service_instance, container_id) {
        return Ok(ReconcileOutcome::IdentityMismatch);
    }
    match observation.state {
        DockerArtifactState::Prepared => Ok(ReconcileOutcome::Prepared),
        DockerArtifactState::Running => Ok(ReconcileOutcome::Running),
        DockerArtifactState::Exited => {
            control
                .remove(container_id)
                .await
                .map_err(|_| reconcile_failed())?;
            if !control
                .verify_absent(container_id)
                .await
                .map_err(|_| reconcile_failed())?
            {
                return Err(reconcile_failed());
            }
            control
                .cleanup_local_artifacts(request)
                .await
                .map_err(|_| reconcile_failed())?;
            Ok(ReconcileOutcome::Terminated)
        }
    }
}

#[derive(Debug)]
pub struct DockerStartupReconcileResult {
    report: SandboxStartupReconcileReport,
    claimed_container_ids: BTreeSet<String>,
    discovered_container_ids: BTreeSet<String>,
    disposed_unclaimed_container_ids: BTreeSet<String>,
    claimed_filesystem_execution_ids: BTreeSet<ExecutionIdentity>,
    discovered_filesystem_execution_ids: BTreeSet<ExecutionIdentity>,
    disposed_unclaimed_filesystem_ids: BTreeSet<ExecutionIdentity>,
}

impl DockerStartupReconcileResult {
    pub fn report(&self) -> &SandboxStartupReconcileReport {
        &self.report
    }

    pub fn into_report(self) -> SandboxStartupReconcileReport {
        self.report
    }

    pub fn claimed_container_ids(&self) -> &BTreeSet<String> {
        &self.claimed_container_ids
    }

    pub fn discovered_container_ids(&self) -> &BTreeSet<String> {
        &self.discovered_container_ids
    }

    pub fn disposed_unclaimed_container_ids(&self) -> &BTreeSet<String> {
        &self.disposed_unclaimed_container_ids
    }

    pub fn claimed_filesystem_execution_ids(&self) -> &BTreeSet<ExecutionIdentity> {
        &self.claimed_filesystem_execution_ids
    }

    pub fn discovered_filesystem_execution_ids(&self) -> &BTreeSet<ExecutionIdentity> {
        &self.discovered_filesystem_execution_ids
    }

    pub fn disposed_unclaimed_filesystem_ids(&self) -> &BTreeSet<ExecutionIdentity> {
        &self.disposed_unclaimed_filesystem_ids
    }
}

pub async fn reconcile_docker_startup<C: DockerRecoveryControl>(
    request: &SandboxStartupReconcileRequest,
    expected_generation: BackendGeneration,
    service_instance: &str,
    control: &C,
    snapshots: &DockerSnapshotStore,
) -> Result<DockerStartupReconcileResult, SandboxRuntimeError> {
    if !valid_service_instance(service_instance) {
        return Err(reconcile_failed());
    }
    let discovered_list = control
        .discover(service_instance)
        .await
        .map_err(|_| reconcile_failed())?;
    let discovered_container_ids = discovered_list.iter().cloned().collect::<BTreeSet<_>>();
    if discovered_list.len() > 4096
        || discovered_container_ids.len() != discovered_list.len()
        || discovered_container_ids
            .iter()
            .any(|id| !valid_container_id(id))
    {
        return Err(reconcile_failed());
    }
    let discovered_filesystem_execution_ids = snapshots
        .discover_owned_execution_roots(service_instance, expected_generation)
        .map_err(|_| reconcile_failed())?;

    let mut claims_by_container = BTreeMap::new();
    let mut claimed_executions = BTreeSet::new();
    for entry in request.entries() {
        if let Some(claim) = entry.claim() {
            if claim.backend() != BackendKind::Docker
                || claim.backend_generation() != expected_generation
            {
                return Err(reconcile_failed());
            }
            let container_id = claim
                .artifact_identity()
                .as_str()
                .strip_prefix("docker-container:v1:")
                .filter(|id| valid_container_id(id))
                .ok_or_else(reconcile_failed)?;
            if claims_by_container
                .insert(container_id.to_owned(), claim)
                .is_some()
                || !claimed_executions.insert(claim.execution_id().clone())
            {
                return Err(reconcile_failed());
            }
        }
    }

    let mut removed_claims = BTreeSet::new();
    let mut claimed_container_ids = BTreeSet::new();
    let mut disposed_unclaimed_container_ids = BTreeSet::new();
    for container_id in &discovered_container_ids {
        let observation = control
            .observe(container_id)
            .await
            .map_err(|_| reconcile_failed())?
            .ok_or_else(reconcile_failed)?;
        if let Some(claim) = claims_by_container.get(container_id) {
            if !observation_matches(&observation, claim, service_instance, container_id) {
                return Err(reconcile_failed());
            }
            claimed_container_ids.insert(container_id.clone());
            removed_claims.insert(claim.execution_id().clone());
        } else {
            let observed_execution = unclaimed_observation_execution(
                &observation,
                service_instance,
                expected_generation,
                container_id,
            )?;
            if claimed_executions.contains(&observed_execution) {
                return Err(reconcile_failed());
            }
            if !request.sweep_unclaimed() {
                continue;
            }
            disposed_unclaimed_container_ids.insert(container_id.clone());
        }
        control
            .remove(container_id)
            .await
            .map_err(|_| reconcile_failed())?;
        if !control
            .verify_absent(container_id)
            .await
            .map_err(|_| reconcile_failed())?
        {
            return Err(reconcile_failed());
        }
    }

    let mut claimed_filesystem_execution_ids = BTreeSet::new();
    let mut disposed_unclaimed_filesystem_ids = BTreeSet::new();
    for execution_id in &discovered_filesystem_execution_ids {
        if claimed_executions.contains(execution_id) {
            claimed_filesystem_execution_ids.insert(execution_id.clone());
            removed_claims.insert(execution_id.clone());
        } else if request.sweep_unclaimed() {
            disposed_unclaimed_filesystem_ids.insert(execution_id.clone());
        } else {
            continue;
        }
        snapshots
            .discard_reconciled_execution(execution_id)
            .map_err(|_| reconcile_failed())?;
    }

    if request.sweep_unclaimed()
        && (!control
            .discover(service_instance)
            .await
            .map_err(|_| reconcile_failed())?
            .is_empty()
            || !snapshots
                .discover_owned_execution_roots(service_instance, expected_generation)
                .map_err(|_| reconcile_failed())?
                .is_empty())
    {
        return Err(reconcile_failed());
    }

    let outcomes = request
        .entries()
        .iter()
        .filter(|entry| entry.claim().is_some())
        .map(|entry| {
            StartupClaimOutcome::new(
                entry.execution_id().clone(),
                if removed_claims.contains(entry.execution_id()) {
                    StartupClaimDisposition::Terminated
                } else {
                    StartupClaimDisposition::NotFound
                },
            )
        })
        .collect();
    let report = SandboxStartupReconcileReport::new(
        request,
        outcomes,
        discovered_container_ids.len() as u64,
        discovered_filesystem_execution_ids.len() as u64,
        disposed_unclaimed_container_ids.len() as u64,
        disposed_unclaimed_filesystem_ids.len() as u64,
    )?;
    Ok(DockerStartupReconcileResult {
        report,
        claimed_container_ids,
        discovered_container_ids,
        disposed_unclaimed_container_ids,
        claimed_filesystem_execution_ids,
        discovered_filesystem_execution_ids,
        disposed_unclaimed_filesystem_ids,
    })
}

fn unclaimed_observation_execution(
    observation: &DockerReconcileObservation,
    service_instance: &str,
    expected_generation: BackendGeneration,
    container_id: &str,
) -> Result<ExecutionIdentity, SandboxRuntimeError> {
    let labels = observation.labels();
    let expected_generation = expected_generation.value().to_string();
    let execution_id = labels
        .get("io.zen-agent.execution")
        .and_then(|value| ExecutionIdentity::parse(value).ok())
        .ok_or_else(reconcile_failed)?;
    let valid_lease = labels
        .get("io.zen-agent.lease")
        .is_some_and(|value| SandboxLeaseId::parse(value).is_ok());
    let valid_owner = labels
        .get("io.zen-agent.owner")
        .is_some_and(|value| SecurityDigest::parse(value).is_ok());
    let valid_nonce = labels
        .get("io.zen-agent.nonce")
        .is_some_and(|value| SecurityDigest::parse(value).is_ok());
    if observation.container_id() != container_id
        || !valid_lease
        || !valid_owner
        || !valid_nonce
        || labels.get("io.zen-agent.schema").map(String::as_str) != Some("v0.20.0-m2")
        || labels.get("io.zen-agent.service").map(String::as_str) != Some(service_instance)
        || labels.get("io.zen-agent.generation").map(String::as_str)
            != Some(expected_generation.as_str())
    {
        return Err(reconcile_failed());
    }
    Ok(execution_id)
}

pub async fn terminate_prepared_docker_lease<C: DockerRecoveryControl>(
    prepared: &mut DockerPreparedLease,
    control: &C,
) -> Result<SandboxTermination, SandboxRuntimeError> {
    if matches!(
        prepared.lease().state(),
        zen_agent_domain::SandboxLeaseState::Terminated
    ) {
        return Ok(SandboxTermination::AlreadyTerminated);
    }
    let container_id = prepared.container_id().to_owned();
    let already_absent = control
        .verify_absent(&container_id)
        .await
        .map_err(|_| termination_failed())?;
    if !already_absent {
        control
            .remove(&container_id)
            .await
            .map_err(|_| termination_failed())?;
        if !control
            .verify_absent(&container_id)
            .await
            .map_err(|_| termination_failed())?
        {
            return Err(termination_failed());
        }
    }
    prepared
        .discard_snapshot()
        .map_err(|_| termination_failed())?;
    Ok(prepared.lease_mut().mark_terminated())
}

pub async fn terminate_attached_docker_session<C: DockerRecoveryControl>(
    session: &mut DockerAttachedSession,
    container_id: &str,
    control: &C,
) -> Result<(), SandboxRuntimeError> {
    if !valid_container_id(container_id) {
        return Err(termination_failed());
    }
    session.terminate().await;
    let already_absent = control
        .verify_absent(container_id)
        .await
        .map_err(|_| termination_failed())?;
    if !already_absent {
        control
            .remove(container_id)
            .await
            .map_err(|_| termination_failed())?;
        if !control
            .verify_absent(container_id)
            .await
            .map_err(|_| termination_failed())?
        {
            return Err(termination_failed());
        }
    }
    Ok(())
}

pub async fn collect_successful_docker_lease<C: DockerSuccessfulOutputControl>(
    prepared: &mut DockerPreparedLease,
    control: &C,
) -> Result<DockerOutputCandidate, SandboxRuntimeError> {
    if prepared.lease().state() != zen_agent_domain::SandboxLeaseState::Running {
        return Err(termination_failed());
    }
    let container_id = prepared.container_id().to_owned();
    let newly_staged = !prepared.has_pending_output();
    if newly_staged {
        let tar = control
            .copy_output(&container_id)
            .await
            .map_err(|_| termination_failed())?;
        prepared.stage_output(tar)?;
        control
            .remove(&container_id)
            .await
            .map_err(|_| termination_failed())?;
    } else if !control
        .verify_absent(&container_id)
        .await
        .map_err(|_| termination_failed())?
    {
        control
            .remove(&container_id)
            .await
            .map_err(|_| termination_failed())?;
    }
    if !control
        .verify_absent(&container_id)
        .await
        .map_err(|_| termination_failed())?
    {
        return Err(termination_failed());
    }
    prepared.discard_snapshot_preserving_output()?;
    prepared.lease_mut().mark_terminated();
    prepared
        .take_pending_output()
        .ok_or_else(termination_failed)
}

fn observation_matches(
    observation: &DockerReconcileObservation,
    request: &ReconcileRequest,
    service_instance: &str,
    container_id: &str,
) -> bool {
    let expected = [
        ("io.zen-agent.schema", "v0.20.0-m2".to_owned()),
        ("io.zen-agent.execution", request.execution_id().to_string()),
        ("io.zen-agent.lease", request.lease_id().to_string()),
        (
            "io.zen-agent.owner",
            raw_digest(request.owner_token().as_str()),
        ),
        ("io.zen-agent.nonce", raw_digest(request.nonce().as_str())),
        (
            "io.zen-agent.generation",
            request.backend_generation().value().to_string(),
        ),
        ("io.zen-agent.service", service_instance.to_owned()),
    ];
    observation.container_id == container_id
        && expected.iter().all(|(key, value)| {
            observation
                .labels
                .get(*key)
                .is_some_and(|actual| actual == value)
        })
}

pub struct DockerLocalBreaker {
    health: Mutex<BackendHealth>,
}

impl Default for DockerLocalBreaker {
    fn default() -> Self {
        Self::new()
    }
}

impl DockerLocalBreaker {
    pub fn new() -> Self {
        Self {
            health: Mutex::new(BackendHealth::Unavailable(reconcile_failed())),
        }
    }

    pub fn health(&self) -> BackendHealth {
        self.health.lock().expect("breaker mutex poisoned").clone()
    }

    pub fn is_ready(&self) -> bool {
        self.health().is_ready()
    }

    pub fn open(&self, reason: &str) {
        let digest = raw_digest(if reason.len() <= 4096 {
            reason
        } else {
            "oversized-recovery-reason"
        });
        let error = SandboxRuntimeError::new(
            SandboxErrorCode::ReconcileFailed,
            format!("docker recovery unavailable: {digest}"),
        )
        .unwrap_or_else(|error| error);
        *self.health.lock().expect("breaker mutex poisoned") = BackendHealth::Unavailable(error);
    }

    pub fn complete_startup(
        &self,
        attestation: SandboxAttestation,
        reconciled_claims: BTreeSet<String>,
        discovered: BTreeSet<String>,
        disposed_unclaimed: BTreeSet<String>,
    ) -> Result<(), SandboxRuntimeError> {
        self.complete_startup_with_filesystem(
            attestation,
            reconciled_claims,
            discovered,
            disposed_unclaimed,
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
        )
    }

    // The six sets are the explicit two-inventory coverage proof; grouping them would make it
    // easier to accidentally substitute or omit one side of either partition.
    #[allow(clippy::too_many_arguments)]
    pub fn complete_startup_with_filesystem(
        &self,
        attestation: SandboxAttestation,
        reconciled_claims: BTreeSet<String>,
        discovered: BTreeSet<String>,
        disposed_unclaimed: BTreeSet<String>,
        claimed_filesystem: BTreeSet<ExecutionIdentity>,
        discovered_filesystem: BTreeSet<ExecutionIdentity>,
        disposed_unclaimed_filesystem: BTreeSet<ExecutionIdentity>,
    ) -> Result<(), SandboxRuntimeError> {
        if reconciled_claims.len() > 4096
            || discovered.len() > 4096
            || disposed_unclaimed.len() > 4096
            || claimed_filesystem.len() > 4096
            || discovered_filesystem.len() > 4096
            || disposed_unclaimed_filesystem.len() > 4096
            || reconciled_claims
                .iter()
                .chain(&discovered)
                .chain(&disposed_unclaimed)
                .any(|id| !valid_container_id(id))
            || !disposed_unclaimed.is_subset(&discovered)
            || !reconciled_claims.is_disjoint(&disposed_unclaimed)
            || !discovered
                .iter()
                .all(|id| reconciled_claims.contains(id) || disposed_unclaimed.contains(id))
            || !disposed_unclaimed_filesystem.is_subset(&discovered_filesystem)
            || !claimed_filesystem.is_disjoint(&disposed_unclaimed_filesystem)
            || !discovered_filesystem.iter().all(|id| {
                claimed_filesystem.contains(id) || disposed_unclaimed_filesystem.contains(id)
            })
        {
            self.open("incomplete startup reconciliation");
            return Err(reconcile_failed());
        }
        *self.health.lock().expect("breaker mutex poisoned") = BackendHealth::Ready(attestation);
        Ok(())
    }
}

fn valid_container_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_service_instance(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn raw_digest(value: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(value.as_bytes()))
}

fn reconcile_failed() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::ReconcileFailed)
}

fn termination_failed() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::TerminationFailed)
}

pub fn build_docker_start_invocation(
    profile: &DockerSandboxProfileConfig,
    docker_config_root: &Path,
    container_id: &str,
) -> Result<DockerInvocation, DockerTransportError> {
    if !docker_config_root.is_absolute()
        || container_id.len() != 64
        || !container_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(DockerTransportError::InvalidInvocation);
    }
    DockerInvocation::new(
        PathBuf::from(&profile.control.cli_path),
        vec![
            "--host".to_owned(),
            profile.control.endpoint.clone(),
            "--config".to_owned(),
            docker_config_root.to_string_lossy().into_owned(),
            "start".to_owned(),
            "--attach".to_owned(),
            "--interactive".to_owned(),
            container_id.to_owned(),
        ],
        control::sanitized_platform_environment(),
        Vec::new(),
        Duration::from_secs(profile.control.control_timeout_seconds),
        usize::try_from(profile.max_output_bytes)
            .map_err(|_| DockerTransportError::InvalidInvocation)?,
    )
}

pub async fn drive_one_shot_attached(
    attached: &mut dyn DockerAttachedProcess,
    activation: Frame,
    limits: zen_agent_sandbox_protocol::ProtocolLimits,
    max_output_bytes: u64,
    timeout: Duration,
) -> Result<SandboxExecResult, SandboxRuntimeError> {
    drive_one_shot_attached_expected(
        attached,
        activation,
        limits,
        max_output_bytes,
        timeout,
        None,
    )
    .await
}

async fn drive_one_shot_attached_expected(
    attached: &mut dyn DockerAttachedProcess,
    activation: Frame,
    limits: ProtocolLimits,
    max_output_bytes: u64,
    timeout: Duration,
    expected_executable_identity: Option<&str>,
) -> Result<SandboxExecResult, SandboxRuntimeError> {
    if !matches!(
        &activation,
        Frame::Activate {
            mode: zen_agent_sandbox_protocol::ActivationMode::OneShot,
            ttl_ms: None,
            ..
        }
    ) || timeout.is_zero()
    {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::LeaseStateInvalid,
        ));
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let result = receive_one_shot_terminal_barrier(
        attached,
        activation,
        limits,
        max_output_bytes,
        timeout,
        expected_executable_identity,
    )
    .await?;
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    release_one_shot_terminal_barrier(attached, limits, remaining).await?;
    Ok(result)
}

async fn receive_one_shot_terminal_barrier(
    attached: &mut dyn DockerAttachedProcess,
    activation: Frame,
    limits: ProtocolLimits,
    max_output_bytes: u64,
    timeout: Duration,
    expected_executable_identity: Option<&str>,
) -> Result<SandboxExecResult, SandboxRuntimeError> {
    fn failure(stage: &'static str) -> SandboxRuntimeError {
        SandboxRuntimeError::new(SandboxErrorCode::StartAmbiguous, stage)
            .unwrap_or_else(|error| error)
    }
    let operation = async {
        attached
            .write_frame(&activation, limits)
            .await
            .map_err(|_| failure("docker.one_shot.activation_delivery"))?;
        let mut protocol = DockerOneShotProtocol::new_with_expected_identity(
            max_output_bytes,
            expected_executable_identity,
        )?;
        loop {
            let frame = attached.read_frame(limits).await.map_err(|error| {
                failure(if !protocol.ready {
                    if error == DockerTransportError::ProtocolTruncated {
                        "docker.one_shot.eof_before_ready"
                    } else {
                        "docker.one_shot.reply_before_ready"
                    }
                } else if protocol.stdout.is_empty() && protocol.stderr.is_empty() {
                    "docker.one_shot.reply_after_ready"
                } else {
                    "docker.one_shot.reply_after_output"
                })
            })?;
            if let Some(result) = protocol.accept(frame)? {
                return Ok(result);
            }
        }
    };
    match tokio::time::timeout(timeout, operation).await {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(error)) => {
            bounded_kill(attached).await;
            Err(error)
        }
        Err(_) => {
            bounded_kill(attached).await;
            Err(failure("docker.one_shot.terminal_deadline"))
        }
    }
}

async fn release_one_shot_terminal_barrier(
    attached: &mut dyn DockerAttachedProcess,
    limits: ProtocolLimits,
    timeout: Duration,
) -> Result<(), SandboxRuntimeError> {
    if timeout.is_zero() {
        bounded_kill(attached).await;
        return Err(start_ambiguous());
    }
    let release = tokio::time::timeout(timeout, async {
        attached
            .write_frame(&Frame::Terminate, limits)
            .await
            .map_err(|_| start_ambiguous())?;
        let exit_code = attached.wait().await.map_err(|_| start_ambiguous())?;
        // The authenticated Exit frame is the workload status. The trusted bridge
        // must itself exit zero after the host releases the export barrier.
        if exit_code != 0 {
            return Err(start_ambiguous());
        }
        Ok(())
    })
    .await;
    match release {
        Ok(Ok(())) => Ok(()),
        _ => {
            bounded_kill(attached).await;
            Err(start_ambiguous())
        }
    }
}

pub async fn activate_prepared_docker_one_shot<
    C: DockerLifecycleControl,
    O: DockerSuccessfulOutputControl,
>(
    profile: &DockerSandboxProfileConfig,
    docker_config_root: &Path,
    prepared: &mut DockerPreparedLease,
    request: SandboxExecRequest,
    environment: BTreeMap<String, String>,
    control: &C,
    output_control: &O,
) -> Result<SandboxExecResult, SandboxRuntimeError> {
    prepared
        .lease_mut()
        .authorize_activation(ExecutionMode::OneShot, &request)?;
    prepared.snapshot().revalidate()?;
    control.revalidate(profile, prepared).await?;

    let container_id = prepared.container_id().to_owned();
    let working_directory = prepared.working_directory().to_owned();
    let executable_identity = prepared.executable_identity().to_owned();
    let wall_clock_ms = prepared.wall_clock_ms();
    let invocation = build_docker_start_invocation(profile, docker_config_root, &container_id)
        .map_err(|_| start_ambiguous())?;
    let mut attached = control.start(invocation).await?;
    let activation = Frame::Activate {
        request_digest: request.request_digest().as_str().to_owned(),
        mode: ActivationMode::OneShot,
        argv: request.argv().to_vec(),
        working_directory,
        environment,
        max_output_bytes: request.max_output_bytes(),
        ttl_ms: None,
        stdin: request.stdin().to_vec(),
    };
    let max_frame_bytes = usize::try_from(profile.max_input_bytes)
        .unwrap_or(usize::MAX)
        .clamp(1, 1024 * 1024);
    let max_reply_bytes = usize::try_from(request.max_output_bytes())
        .unwrap_or(usize::MAX)
        .clamp(1, 16 * 1024 * 1024);
    let limits = ProtocolLimits::new(64 * 1024, max_frame_bytes, max_frame_bytes, max_reply_bytes)
        .map_err(|_| start_ambiguous())?;
    let result = receive_one_shot_terminal_barrier(
        attached.as_mut(),
        activation,
        limits,
        request.max_output_bytes(),
        Duration::from_millis(wall_clock_ms),
        Some(&executable_identity),
    )
    .await;
    match result {
        Ok(result) => {
            prepared.lease_mut().mark_running()?;
            if result.exit_code() == 0 && prepared.output_requested() {
                let tar = match output_control.copy_output(&container_id).await {
                    Ok(tar) => tar,
                    Err(_) => {
                        let _ = output_control.remove(&container_id).await;
                        return Err(termination_failed());
                    }
                };
                if prepared.stage_output(tar).is_err() {
                    let _ = output_control.remove(&container_id).await;
                    return Err(termination_failed());
                }
            }
            let release_timeout = Duration::from_secs(profile.control.control_timeout_seconds);
            if release_one_shot_terminal_barrier(attached.as_mut(), limits, release_timeout)
                .await
                .is_err()
            {
                let _ = output_control.remove(&container_id).await;
                return Err(termination_failed());
            }
            Ok(result)
        }
        Err(error) => {
            if control.remove(&container_id).await.is_err() {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::TerminationFailed,
                ));
            }
            Err(error)
        }
    }
}

pub async fn activate_prepared_docker_process_session<
    C: DockerLifecycleControl + DockerRecoveryControl,
>(
    profile: &DockerSandboxProfileConfig,
    docker_config_root: &Path,
    prepared: &mut DockerPreparedLease,
    request: SandboxExecRequest,
    environment: BTreeMap<String, String>,
    control: &C,
) -> Result<DockerAttachedSession, SandboxRuntimeError> {
    prepared
        .lease_mut()
        .authorize_activation(ExecutionMode::ProcessSession, &request)?;
    prepared.snapshot().revalidate()?;
    control.revalidate(profile, prepared).await?;

    let container_id = prepared.container_id().to_owned();
    let working_directory = prepared.working_directory().to_owned();
    let executable_identity = prepared.executable_identity().to_owned();
    let wall_clock_ms = prepared.wall_clock_ms();
    let ttl_ms = prepared
        .process_session_ttl_seconds()
        .and_then(|seconds| seconds.checked_mul(1_000))
        .ok_or_else(lease_invalid)?;
    let invocation = build_docker_start_invocation(profile, docker_config_root, &container_id)
        .map_err(|_| start_ambiguous())?;
    let attached = match control.start(invocation).await {
        Ok(attached) => attached,
        Err(error) => {
            terminate_prepared_docker_lease(prepared, control).await?;
            return Err(error);
        }
    };
    let activation = Frame::Activate {
        request_digest: request.request_digest().as_str().to_owned(),
        mode: ActivationMode::ProcessSession,
        argv: request.argv().to_vec(),
        working_directory,
        environment,
        max_output_bytes: request.max_output_bytes(),
        ttl_ms: Some(ttl_ms),
        stdin: request.stdin().to_vec(),
    };
    let max_frame_bytes = usize::try_from(prepared.max_input_bytes())
        .unwrap_or(usize::MAX)
        .clamp(1, 1024 * 1024);
    let max_reply_bytes = usize::try_from(request.max_output_bytes())
        .unwrap_or(usize::MAX)
        .clamp(1, 16 * 1024 * 1024);
    let limits = ProtocolLimits::new(64 * 1024, max_frame_bytes, max_frame_bytes, max_reply_bytes)
        .map_err(|_| start_ambiguous())?;
    let session = DockerAttachedSession::start_with_expected_identity(
        attached,
        activation,
        limits,
        request.max_output_bytes(),
        Duration::from_millis(wall_clock_ms),
        &executable_identity,
    )
    .await;
    match session {
        Ok(session) => {
            prepared.lease_mut().mark_running()?;
            Ok(session)
        }
        Err(error) => {
            terminate_prepared_docker_lease(prepared, control).await?;
            Err(error)
        }
    }
}

pub struct DockerAttachedSession {
    attached: Box<dyn DockerAttachedProcess>,
    protocol: DockerProcessSessionProtocol,
    limits: zen_agent_sandbox_protocol::ProtocolLimits,
    io_timeout: Duration,
    ready_pid: u32,
    executable_identity: String,
    closed: bool,
}

impl DockerAttachedSession {
    pub async fn start(
        attached: Box<dyn DockerAttachedProcess>,
        activation: Frame,
        limits: ProtocolLimits,
        max_reply_bytes: u64,
        timeout: Duration,
    ) -> Result<Self, SandboxRuntimeError> {
        Self::start_internal(attached, activation, limits, max_reply_bytes, timeout, None).await
    }

    pub async fn start_with_expected_identity(
        attached: Box<dyn DockerAttachedProcess>,
        activation: Frame,
        limits: ProtocolLimits,
        max_reply_bytes: u64,
        timeout: Duration,
        expected_executable_identity: &str,
    ) -> Result<Self, SandboxRuntimeError> {
        Self::start_internal(
            attached,
            activation,
            limits,
            max_reply_bytes,
            timeout,
            Some(expected_executable_identity),
        )
        .await
    }

    async fn start_internal(
        mut attached: Box<dyn DockerAttachedProcess>,
        activation: Frame,
        limits: ProtocolLimits,
        max_reply_bytes: u64,
        timeout: Duration,
        expected_executable_identity: Option<&str>,
    ) -> Result<Self, SandboxRuntimeError> {
        if !matches!(
            &activation,
            Frame::Activate {
                mode: zen_agent_sandbox_protocol::ActivationMode::ProcessSession,
                ttl_ms: Some(1..),
                ..
            }
        ) || timeout.is_zero()
        {
            return Err(lease_invalid());
        }
        let ready = tokio::time::timeout(timeout, async {
            attached
                .write_frame(&activation, limits)
                .await
                .map_err(|_| DockerTransportError::ProtocolFailure)?;
            attached.read_frame(limits).await
        })
        .await;
        let ready = match ready {
            Ok(Ok(frame)) => frame,
            _ => {
                bounded_kill(attached.as_mut()).await;
                return Err(start_ambiguous());
            }
        };
        let (ready_pid, executable_identity) = match &ready {
            Frame::Ready {
                pid,
                executable_identity,
            } => (*pid, executable_identity.clone()),
            _ => (0, String::new()),
        };
        let mut protocol = DockerProcessSessionProtocol::new(max_reply_bytes)?;
        if let Frame::Ready {
            executable_identity,
            ..
        } = &ready
        {
            if expected_executable_identity.is_some_and(|expected| expected != executable_identity)
            {
                bounded_kill(attached.as_mut()).await;
                return Err(start_ambiguous());
            }
        }
        if let Err(error) = protocol.accept_ready(ready) {
            bounded_kill(attached.as_mut()).await;
            return Err(error);
        }
        Ok(Self {
            attached,
            protocol,
            limits,
            io_timeout: timeout,
            ready_pid,
            executable_identity,
            closed: false,
        })
    }

    pub const fn ready_pid(&self) -> u32 {
        self.ready_pid
    }

    pub fn executable_identity(&self) -> &str {
        &self.executable_identity
    }

    pub async fn exchange(
        &mut self,
        exchange: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        if self.closed {
            return Err(session_expired());
        }
        let timeout = Duration::from_millis(exchange.timeout_ms());
        let deadline = tokio::time::Instant::now() + timeout;
        let request_delivery_timeout =
            Duration::from_millis(request_delivery_timeout_ms(exchange.timeout_ms()));
        let frame = self.protocol.begin_exchange(&exchange)?;
        let delivery = tokio::time::timeout(
            request_delivery_timeout,
            self.attached.write_frame(&frame, self.limits),
        )
        .await;
        if !matches!(delivery, Ok(Ok(()))) {
            self.close().await;
            return Err(session_expired());
        }
        let operation = async {
            loop {
                let frame = self
                    .attached
                    .read_frame(self.limits)
                    .await
                    .map_err(|_| session_expired())?;
                if let Some(reply) = self.protocol.accept_reply(frame)? {
                    return Ok(reply);
                }
            }
        };
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, operation).await {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(error)) => {
                self.close().await;
                Err(error)
            }
            Err(_) => {
                self.close().await;
                Err(session_expired())
            }
        }
    }

    pub async fn terminate(&mut self) {
        if !self.closed {
            let _ = tokio::time::timeout(
                self.io_timeout,
                self.attached.write_frame(&Frame::Terminate, self.limits),
            )
            .await;
            self.close().await;
        }
    }

    async fn close(&mut self) {
        self.closed = true;
        bounded_kill(self.attached.as_mut()).await;
    }
}

async fn bounded_kill(attached: &mut dyn DockerAttachedProcess) {
    let _ = tokio::time::timeout(Duration::from_secs(1), attached.kill()).await;
}

pub struct DockerOneShotProtocol {
    max_output_bytes: u64,
    expected_executable_identity: Option<String>,
    ready: bool,
    finished: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl DockerOneShotProtocol {
    pub fn new(max_output_bytes: u64) -> Result<Self, SandboxRuntimeError> {
        Self::new_with_expected_identity(max_output_bytes, None)
    }

    fn new_with_expected_identity(
        max_output_bytes: u64,
        expected_executable_identity: Option<&str>,
    ) -> Result<Self, SandboxRuntimeError> {
        if !(1..=16 * 1024 * 1024).contains(&max_output_bytes) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::OutputLimitExceeded,
            ));
        }
        Ok(Self {
            max_output_bytes,
            expected_executable_identity: expected_executable_identity.map(str::to_owned),
            ready: false,
            finished: false,
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    }

    pub fn accept(
        &mut self,
        frame: Frame,
    ) -> Result<Option<SandboxExecResult>, SandboxRuntimeError> {
        if self.finished {
            return Err(start_ambiguous());
        }
        match frame {
            Frame::Ready {
                pid,
                executable_identity,
            } if !self.ready
                && pid != 0
                && !executable_identity.is_empty()
                && executable_identity.len() <= 256
                && !executable_identity.chars().any(char::is_control)
                && self
                    .expected_executable_identity
                    .as_deref()
                    .is_none_or(|expected| expected == executable_identity) =>
            {
                self.ready = true;
                Ok(None)
            }
            Frame::Stdout {
                exchange_id: None,
                payload,
            } if self.ready => {
                self.append_output(true, payload)?;
                Ok(None)
            }
            Frame::Stderr {
                exchange_id: None,
                payload,
            } if self.ready => {
                self.append_output(false, payload)?;
                Ok(None)
            }
            Frame::Exit { code } if self.ready => {
                self.finished = true;
                SandboxExecResult::new(
                    code,
                    std::mem::take(&mut self.stdout),
                    std::mem::take(&mut self.stderr),
                    false,
                    self.max_output_bytes,
                )
                .map(Some)
            }
            _ => Err(start_ambiguous()),
        }
    }

    fn append_output(&mut self, stdout: bool, payload: Vec<u8>) -> Result<(), SandboxRuntimeError> {
        let total = self
            .stdout
            .len()
            .checked_add(self.stderr.len())
            .and_then(|value| value.checked_add(payload.len()))
            .ok_or_else(output_limit)?;
        if total as u64 > self.max_output_bytes {
            return Err(output_limit());
        }
        if stdout {
            self.stdout.extend(payload);
        } else {
            self.stderr.extend(payload);
        }
        Ok(())
    }
}

pub struct DockerProcessSessionProtocol {
    max_reply_bytes: u64,
    ready: bool,
    next_exchange_id: u64,
    active: Option<(u64, u64)>,
    reply: Vec<u8>,
    unsolicited: Vec<u8>,
    diagnostic_bytes: u64,
}

impl DockerProcessSessionProtocol {
    pub fn new(max_reply_bytes: u64) -> Result<Self, SandboxRuntimeError> {
        if !(1..=16 * 1024 * 1024).contains(&max_reply_bytes) {
            return Err(output_limit());
        }
        Ok(Self {
            max_reply_bytes,
            ready: false,
            next_exchange_id: 0,
            active: None,
            reply: Vec::new(),
            unsolicited: Vec::new(),
            diagnostic_bytes: 0,
        })
    }

    pub fn accept_ready(&mut self, frame: Frame) -> Result<(), SandboxRuntimeError> {
        match frame {
            Frame::Ready {
                pid,
                executable_identity,
            } if !self.ready
                && pid != 0
                && !executable_identity.is_empty()
                && executable_identity.len() <= 256
                && !executable_identity.chars().any(char::is_control) =>
            {
                self.ready = true;
                Ok(())
            }
            _ => Err(start_ambiguous()),
        }
    }

    pub fn begin_exchange(
        &mut self,
        exchange: &BoundedStdioExchange,
    ) -> Result<Frame, SandboxRuntimeError> {
        if !self.ready || self.active.is_some() || exchange.max_reply_bytes() > self.max_reply_bytes
        {
            return Err(lease_invalid());
        }
        let pending_output_bytes = self
            .diagnostic_bytes
            .checked_add(self.unsolicited.len() as u64)
            .ok_or_else(output_limit)?;
        if pending_output_bytes > exchange.max_reply_bytes() {
            return Err(output_limit());
        }
        let exchange_id = self
            .next_exchange_id
            .checked_add(1)
            .ok_or_else(lease_invalid)?;
        self.next_exchange_id = exchange_id;
        self.active = Some((exchange_id, exchange.max_reply_bytes()));
        self.reply.clear();
        Ok(Frame::Exchange {
            exchange_id,
            timeout_ms: bridge_response_timeout_ms(exchange.timeout_ms()),
            payload: exchange.payload().to_vec(),
        })
    }

    pub fn accept_reply(
        &mut self,
        frame: Frame,
    ) -> Result<Option<BoundedStdioReply>, SandboxRuntimeError> {
        match frame {
            Frame::Stdout {
                exchange_id: None,
                payload,
            } => {
                let remaining = self
                    .max_reply_bytes
                    .checked_sub(self.diagnostic_bytes)
                    .and_then(|value| value.checked_sub(self.reply.len() as u64))
                    .ok_or_else(output_limit)?;
                append_bounded(&mut self.unsolicited, payload, remaining)?;
                Ok(None)
            }
            Frame::Stderr {
                exchange_id: None,
                payload,
            } => {
                self.append_diagnostic(payload.len(), self.max_reply_bytes)?;
                Ok(None)
            }
            Frame::Stdout {
                exchange_id: Some(exchange_id),
                payload,
            } => {
                let (active, max_reply_bytes) = self.active.ok_or_else(lease_invalid)?;
                if exchange_id != active {
                    return Err(lease_invalid());
                }
                let remaining = max_reply_bytes
                    .checked_sub(self.unsolicited.len() as u64)
                    .and_then(|value| value.checked_sub(self.diagnostic_bytes))
                    .ok_or_else(output_limit)?;
                append_bounded(&mut self.reply, payload, remaining)?;
                Ok(None)
            }
            Frame::Stderr {
                exchange_id: Some(exchange_id),
                payload,
            } => {
                let (active, max_reply_bytes) = self.active.ok_or_else(lease_invalid)?;
                if exchange_id != active {
                    return Err(lease_invalid());
                }
                self.append_diagnostic(payload.len(), max_reply_bytes)?;
                Ok(None)
            }
            Frame::ReplyEnd {
                exchange_id,
                truncated,
            } => {
                let (active, max_reply_bytes) = self.active.ok_or_else(lease_invalid)?;
                if exchange_id != active {
                    return Err(lease_invalid());
                }
                let mut payload = std::mem::take(&mut self.unsolicited);
                payload.extend(std::mem::take(&mut self.reply));
                self.diagnostic_bytes = 0;
                self.active = None;
                BoundedStdioReply::new(payload, truncated, max_reply_bytes).map(Some)
            }
            _ => Err(lease_invalid()),
        }
    }

    fn append_diagnostic(
        &mut self,
        payload_bytes: usize,
        max_reply_bytes: u64,
    ) -> Result<(), SandboxRuntimeError> {
        let total = self
            .diagnostic_bytes
            .checked_add(self.unsolicited.len() as u64)
            .and_then(|value| value.checked_add(self.reply.len() as u64))
            .and_then(|value| value.checked_add(payload_bytes as u64))
            .ok_or_else(output_limit)?;
        if total > max_reply_bytes {
            return Err(output_limit());
        }
        self.diagnostic_bytes = self
            .diagnostic_bytes
            .checked_add(payload_bytes as u64)
            .ok_or_else(output_limit)?;
        Ok(())
    }
}

const fn bridge_response_timeout_ms(exchange_timeout_ms: u64) -> u64 {
    exchange_timeout_ms / 2 + exchange_timeout_ms % 2
}

const fn request_delivery_timeout_ms(exchange_timeout_ms: u64) -> u64 {
    exchange_timeout_ms / 4
        + if exchange_timeout_ms.is_multiple_of(4) {
            0
        } else {
            1
        }
}

fn append_bounded(
    destination: &mut Vec<u8>,
    payload: Vec<u8>,
    max_bytes: u64,
) -> Result<(), SandboxRuntimeError> {
    let total = destination
        .len()
        .checked_add(payload.len())
        .ok_or_else(output_limit)?;
    if total as u64 > max_bytes {
        return Err(output_limit());
    }
    destination.extend(payload);
    Ok(())
}

fn start_ambiguous() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::StartAmbiguous)
}

fn output_limit() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::OutputLimitExceeded)
}

fn lease_invalid() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid)
}

fn session_expired() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::SessionExpired)
}
