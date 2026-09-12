use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use zen_agent_core::DockerSandboxProfileConfig;
use zen_agent_domain::{
    BoundedStdioExchange, BoundedStdioReply, ExecutionMode, SandboxErrorCode, SandboxExecRequest,
    SandboxExecResult, SandboxRuntimeError,
};
use zen_agent_sandbox_protocol::{ActivationMode, Frame, ProtocolLimits};

use super::{
    control, DockerAttachedProcess, DockerInvocation, DockerPreparedLease, DockerTransportError,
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
    if attached.write_frame(&activation, limits).await.is_err() {
        let _ = attached.kill().await;
        return Err(start_ambiguous());
    }
    let operation = async {
        let mut protocol = DockerOneShotProtocol::new_with_expected_identity(
            max_output_bytes,
            expected_executable_identity,
        )?;
        loop {
            let frame = attached
                .read_frame(limits)
                .await
                .map_err(|_| start_ambiguous())?;
            if let Some(result) = protocol.accept(frame)? {
                let exit_code = attached.wait().await.map_err(|_| start_ambiguous())?;
                if exit_code != result.exit_code() {
                    return Err(start_ambiguous());
                }
                return Ok(result);
            }
        }
    };
    match tokio::time::timeout(timeout, operation).await {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(error)) => {
            let _ = attached.kill().await;
            Err(error)
        }
        Err(_) => {
            let _ = attached.kill().await;
            Err(start_ambiguous())
        }
    }
}

pub async fn activate_prepared_docker_one_shot<C: DockerLifecycleControl>(
    profile: &DockerSandboxProfileConfig,
    docker_config_root: &Path,
    prepared: &mut DockerPreparedLease,
    request: SandboxExecRequest,
    environment: BTreeMap<String, String>,
    control: &C,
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
        .min(1024 * 1024)
        .max(1);
    let max_reply_bytes = usize::try_from(request.max_output_bytes())
        .unwrap_or(usize::MAX)
        .min(16 * 1024 * 1024)
        .max(1);
    let limits = ProtocolLimits::new(64 * 1024, max_frame_bytes, max_frame_bytes, max_reply_bytes)
        .map_err(|_| start_ambiguous())?;
    let result = drive_one_shot_attached_expected(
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

pub async fn activate_prepared_docker_process_session<C: DockerLifecycleControl>(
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
    let attached = control.start(invocation).await?;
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
        .min(1024 * 1024)
        .max(1);
    let max_reply_bytes = usize::try_from(request.max_output_bytes())
        .unwrap_or(usize::MAX)
        .min(16 * 1024 * 1024)
        .max(1);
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
            if control.remove(&container_id).await.is_err() {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::TerminationFailed,
                ));
            }
            Err(error)
        }
    }
}

pub struct DockerAttachedSession {
    attached: Box<dyn DockerAttachedProcess>,
    protocol: DockerProcessSessionProtocol,
    limits: zen_agent_sandbox_protocol::ProtocolLimits,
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
        if attached.write_frame(&activation, limits).await.is_err() {
            let _ = attached.kill().await;
            return Err(start_ambiguous());
        }
        let ready = tokio::time::timeout(timeout, attached.read_frame(limits)).await;
        let ready = match ready {
            Ok(Ok(frame)) => frame,
            _ => {
                let _ = attached.kill().await;
                return Err(start_ambiguous());
            }
        };
        let mut protocol = DockerProcessSessionProtocol::new(max_reply_bytes)?;
        if let Frame::Ready {
            executable_identity,
            ..
        } = &ready
        {
            if expected_executable_identity.is_some_and(|expected| expected != executable_identity)
            {
                let _ = attached.kill().await;
                return Err(start_ambiguous());
            }
        }
        if let Err(error) = protocol.accept_ready(ready) {
            let _ = attached.kill().await;
            return Err(error);
        }
        Ok(Self {
            attached,
            protocol,
            limits,
            closed: false,
        })
    }

    pub async fn exchange(
        &mut self,
        exchange: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        if self.closed {
            return Err(session_expired());
        }
        let timeout = Duration::from_millis(exchange.timeout_ms());
        let frame = self.protocol.begin_exchange(&exchange)?;
        if self
            .attached
            .write_frame(&frame, self.limits)
            .await
            .is_err()
        {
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
        match tokio::time::timeout(timeout, operation).await {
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
            let _ = self
                .attached
                .write_frame(&Frame::Terminate, self.limits)
                .await;
            self.close().await;
        }
    }

    async fn close(&mut self) {
        self.closed = true;
        let _ = self.attached.kill().await;
    }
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
        let exchange_id = self
            .next_exchange_id
            .checked_add(1)
            .ok_or_else(lease_invalid)?;
        self.next_exchange_id = exchange_id;
        self.active = Some((exchange_id, exchange.max_reply_bytes()));
        self.reply.clear();
        Ok(Frame::Exchange {
            exchange_id,
            timeout_ms: exchange.timeout_ms(),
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
            }
            | Frame::Stderr {
                exchange_id: None,
                payload,
            } => {
                append_bounded(&mut self.unsolicited, payload, self.max_reply_bytes)?;
                Ok(None)
            }
            Frame::Stdout {
                exchange_id: Some(exchange_id),
                payload,
            }
            | Frame::Stderr {
                exchange_id: Some(exchange_id),
                payload,
            } => {
                let (active, max_reply_bytes) = self.active.ok_or_else(lease_invalid)?;
                if exchange_id != active {
                    return Err(lease_invalid());
                }
                let remaining = max_reply_bytes
                    .checked_sub(self.unsolicited.len() as u64)
                    .ok_or_else(output_limit)?;
                append_bounded(&mut self.reply, payload, remaining)?;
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
                self.active = None;
                BoundedStdioReply::new(payload, truncated, max_reply_bytes).map(Some)
            }
            _ => Err(lease_invalid()),
        }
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
