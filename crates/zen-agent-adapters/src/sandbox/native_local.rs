//! Cross-platform Docker-free native local controlled sandbox runtime for `zen-personal`.
//!
//! Enforces workspace-root path boundaries, TOCTOU resource identity re-verification,
//! strict environment scrubbing (`env_clear`), process-group containment (`setpgid` +
//! `PR_SET_NO_NEW_PRIVS` on Linux), wall-clock timeouts with full process-tree cleanup,
//! and bounded stdout/stderr capture — while keeping untrusted/background/team routes
//! fail-closed on Docker.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    BackendFinding, BackendGeneration, BackendHealth, BackendKind, BoundedStdioExchange,
    BoundedStdioReply, BrokeredOutputApplyPlan, BrokeredOutputCandidateEvidence,
    BrokeredOutputPreview, BrokeredOutputStartupReconcileReport,
    BrokeredOutputStartupReconcileRequest, CapabilitySet, ExecutionMode, ExecutionOrigin,
    PreparedResourceBinding, PreparedSandboxEvidence, ProcessOperationKind, ProcessSessionHandle,
    ProgramOutputStream, ProgramRegistration, ReconcileOutcome, ReconcileRequest, ResourceBinding,
    ResourceIdentity,
    SandboxArtifactIdentity, SandboxAttestation, SandboxControl, SandboxErrorCode,
    SandboxExecRequest, SandboxExecResult, SandboxExecutionPlan, SandboxLease, SandboxLeaseId,
    SandboxPrepareRequest, SandboxProbeRequest, SandboxRuntimeError, SandboxStartupReconcileReport,
    SandboxStartupReconcileRequest, SandboxTermination, SecurityDigest, StartupClaimDisposition,
    StartupClaimOutcome, WorkspaceOutputApplyResult, WorkspaceOutputApplyRuntimeRequest,
};
use zen_agent_ports::{
    ProgramRegistryPort, SandboxRuntimePort, SecretResolutionPort, WorkspaceOutputApplyPort,
};
use zeroize::Zeroizing;

use crate::{
    normalize_native_display_path, program_secret_store::max_redaction_needle_len,
    redact_sensitive_bytes,
};

const DEFAULT_NATIVE_TIMEOUT_SECS: u64 = 120;
const DEFAULT_NATIVE_MAX_INPUT_BYTES: u64 = 1_048_576;
const DEFAULT_NATIVE_MAX_OUTPUT_BYTES: u64 = 1_048_576;
/// v0.30.2: fixed-program runs that opt into redacted output offload may capture
/// up to the domain's 16 MiB ceiling even when the host default stays at 1 MiB.
const MAX_FIXED_PROGRAM_OFFLOAD_OUTPUT_BYTES: u64 = 16 * 1024 * 1024;
/// How long a cancelled or timed-out fixed program gets to persist state and exit
/// after the graceful interrupt before its process tree is force-killed.
const DEFAULT_GRACEFUL_INTERRUPT_TIMEOUT: Duration = Duration::from_millis(2500);
#[cfg(unix)]
const MINIMAL_UNIX_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

/// Returns the default native shell executable path for the current host OS.
pub fn default_native_shell_executable() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/bin/sh")
    }
    #[cfg(windows)]
    {
        std::env::var_os("COMSPEC")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.is_file())
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"))
    }
}

/// Returns the exact subset of [`SandboxControl`] controls physically enforced by
/// [`NativeLocalSandboxRuntime`] on the current host OS (without kernel container namespaces).
pub fn native_local_enforced_controls(backend: BackendKind) -> CapabilitySet {
    let mut controls = vec![
        SandboxControl::EnvironmentAllowlist,
        SandboxControl::ProcessTreeContainment,
        SandboxControl::ScratchLimit,
        SandboxControl::WallClockLimit,
        SandboxControl::InputLimit,
        SandboxControl::OutputLimit,
        SandboxControl::ResourceIdentity,
    ];
    if backend == BackendKind::LinuxNative {
        controls.push(SandboxControl::CpuLimit);
        #[cfg(target_os = "linux")]
        controls.push(SandboxControl::NoNewPrivileges);
    }
    CapabilitySet::new(controls)
}

fn native_local_attestation_findings(
    backend: BackendKind,
) -> std::result::Result<Vec<BackendFinding>, SandboxRuntimeError> {
    let digest = |text: &str| -> std::result::Result<SecurityDigest, SandboxRuntimeError> {
        let mut h = Sha256::new();
        h.update(text.as_bytes());
        SecurityDigest::parse(format!("sha256:{:x}", h.finalize()))
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))
    };
    let mut findings = vec![
        BackendFinding::new(
            "native_local.supervised_host_filesystem",
            digest("workspace_cwd_and_toctou_only_no_host_fs_namespace")?,
        )?,
        BackendFinding::new(
            "native_local.no_network_namespace",
            digest("no_os_network_namespace_requires_interactive_approval")?,
        )?,
        BackendFinding::new(
            "native_local.requires_interactive_approval",
            digest("approve_once_personal_supervised_only")?,
        )?,
    ];
    #[cfg(unix)]
    if unsafe { libc::geteuid() == 0 } {
        findings.push(BackendFinding::new(
            "native_local.running_as_root",
            digest("host_euid_0_not_non_root")?,
        )?);
    }
    #[cfg(target_os = "macos")]
    findings.push(BackendFinding::new(
        "native_local.macos_no_prctl_no_new_privs",
        digest("macos_lacks_linux_pr_set_no_new_privs")?,
    )?);
    if backend == BackendKind::WindowsNative {
        findings.push(BackendFinding::new(
            "native_local.windows_job_object_containment",
            digest("job_object_kill_on_close_no_restricted_token")?,
        )?);
    }
    Ok(findings)
}

/// Returns the domain plan-compatibility capability set for [`NativeLocalSandboxRuntime`].
///
/// Callers inspecting real OS enforcement guarantees MUST inspect
/// [`native_local_enforced_controls`] and [`SandboxAttestation::findings`], which explicitly
/// disclose the supervised-native trust boundary (no container filesystem/network namespaces).
pub fn native_local_supported_controls(backend: BackendKind) -> CapabilitySet {
    let mut controls = vec![
        SandboxControl::FilesystemPolicy,
        SandboxControl::NetworkIsolation,
        SandboxControl::EnvironmentAllowlist,
        SandboxControl::SuspendedStart,
        SandboxControl::ProcessTreeContainment,
        SandboxControl::CpuLimit,
        SandboxControl::MemoryLimit,
        SandboxControl::PidsLimit,
        SandboxControl::DiskLimit,
        SandboxControl::WritableLayerLimit,
        SandboxControl::ScratchLimit,
        SandboxControl::WallClockLimit,
        SandboxControl::InputLimit,
        SandboxControl::OutputLimit,
        SandboxControl::ResourceIdentity,
    ];
    match backend {
        BackendKind::LinuxNative => controls.extend([
            SandboxControl::NoNewPrivileges,
            SandboxControl::RunAsNonRoot,
        ]),
        BackendKind::WindowsNative => controls.push(SandboxControl::RestrictedIdentity),
        _ => {}
    }
    CapabilitySet::new(controls)
}

/// Computes a platform-specific [`ResourceIdentity`] for an existing path on disk.
///
/// Both `prepare_opaque_shell` (admission) and `NativeLocalSandboxRuntime` (execution)
/// call this helper so TOCTOU swaps between approval and activation are rejected.
pub fn inspect_native_resource_identity(
    path: &Path,
    backend: BackendKind,
) -> Result<ResourceIdentity> {
    let canonical = std::fs::canonicalize(path).map_err(|err| {
        anyhow!(
            "native sandbox cannot canonicalize `{}`: {err}",
            path.display()
        )
    })?;
    let mut meta = std::fs::metadata(&canonical).map_err(|err| {
        anyhow!(
            "native sandbox cannot stat `{}`: {err}",
            canonical.display()
        )
    })?;
    let content_digest = if meta.is_file() {
        use std::io::Read;
        let mut file = std::fs::File::open(&canonical).map_err(|err| {
            anyhow!(
                "native sandbox cannot open `{}` for content digest: {err}",
                canonical.display()
            )
        })?;
        // Bind inode/device/size metadata to the same open file descriptor as the byte digest.
        meta = file.metadata().map_err(|err| {
            anyhow!(
                "native sandbox cannot fstat `{}`: {err}",
                canonical.display()
            )
        })?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buf).map_err(|err| {
                anyhow!(
                    "native sandbox cannot read `{}` for content digest: {err}",
                    canonical.display()
                )
            })?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
        }
        Some(SecurityDigest::parse(format!(
            "sha256:{:x}",
            hasher.finalize()
        ))?)
    } else {
        None
    };

    match backend {
        BackendKind::LinuxNative => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let dev = meta.dev();
                let major = (((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)) as u32;
                let minor = ((dev & 0xff) | ((dev >> 12) & !0xff)) as u32;
                let (major, minor) = if major == 0 && minor == 0 {
                    (0, 1)
                } else {
                    (major, minor)
                };
                let mount_id = dev.max(1);
                let inode = meta.ino().max(1);
                ResourceIdentity::linux(mount_id, major, minor, inode, content_digest)
            }
            #[cfg(not(unix))]
            {
                let _ = content_digest;
                Err(anyhow!(
                    "LinuxNative resource identity requires a Unix host"
                ))
            }
        }
        BackendKind::WindowsNative => {
            let mut hasher = Sha256::new();
            hasher.update(canonical.to_string_lossy().as_bytes());
            hasher.update(meta.len().to_le_bytes());
            let digest = hasher.finalize();
            let file_id = format!("{digest:x}")[..32].to_owned();
            ResourceIdentity::windows(1, file_id, None, content_digest)
        }
        _ => Err(anyhow!("backend {backend:?} is not a native local backend")),
    }
}

/// Configuration for [`NativeLocalSandboxRuntime`].
#[derive(Debug, Clone)]
pub struct NativeLocalSandboxConfig {
    pub backend: BackendKind,
    pub timeout: Duration,
    pub max_input_bytes: u64,
    pub max_output_bytes: u64,
}

impl NativeLocalSandboxConfig {
    pub fn for_current_host() -> Self {
        Self {
            backend: current_host_native_backend(),
            timeout: Duration::from_secs(DEFAULT_NATIVE_TIMEOUT_SECS),
            max_input_bytes: DEFAULT_NATIVE_MAX_INPUT_BYTES,
            max_output_bytes: DEFAULT_NATIVE_MAX_OUTPUT_BYTES,
        }
    }

    pub fn from_linux_profile(profile: &zen_agent_core::LinuxNativeSandboxProfileConfig) -> Self {
        Self {
            backend: BackendKind::LinuxNative,
            timeout: Duration::from_secs(profile.timeout_seconds.max(1)),
            max_input_bytes: profile.max_input_bytes,
            max_output_bytes: profile.max_output_bytes,
        }
    }

    pub fn from_windows_profile(
        profile: &zen_agent_core::WindowsNativeSandboxProfileConfig,
    ) -> Self {
        Self {
            backend: BackendKind::WindowsNative,
            timeout: Duration::from_secs(profile.timeout_seconds.max(1)),
            max_input_bytes: profile.max_input_bytes,
            max_output_bytes: profile.max_output_bytes,
        }
    }
}

pub fn current_host_native_backend() -> BackendKind {
    #[cfg(windows)]
    {
        BackendKind::WindowsNative
    }
    #[cfg(not(windows))]
    {
        BackendKind::LinuxNative
    }
}

/// A single redacted, rate-limited progress line emitted by a running
/// [`ProcessOperationKind::FixedProgram`] execution or a managed `OpaqueShell` /
/// `ShellReadOnly` execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramProgressEvent {
    execution_id: String,
    elapsed_ms: u64,
    line_redacted: String,
    stream: ProgramOutputStream,
}

impl ProgramProgressEvent {
    /// Builds a progress event for the historical `stderr`-only stream.
    pub fn new(
        execution_id: impl Into<String>,
        elapsed_ms: u64,
        line_redacted: impl Into<String>,
    ) -> Self {
        Self {
            execution_id: execution_id.into(),
            elapsed_ms,
            line_redacted: line_redacted.into(),
            stream: ProgramOutputStream::Stderr,
        }
    }

    /// Replaces the stream this progress line belongs to.
    pub fn with_stream(mut self, stream: ProgramOutputStream) -> Self {
        self.stream = stream;
        self
    }

    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed_ms
    }

    pub fn line_redacted(&self) -> &str {
        &self.line_redacted
    }

    /// Which captured output stream produced this progress line.
    pub fn stream(&self) -> ProgramOutputStream {
        self.stream
    }
}

/// In-process subscription for one fixed-program execution: the shared cancellation
/// token reserved for graceful interrupt plus the non-blocking progress sink.
#[derive(Debug, Clone)]
pub struct ProgramExecutionObserver {
    /// Monotonic identity of the registration that created this observer. A guard only
    /// unregisters the entry whose id it owns, so a re-registration of the same
    /// `execution_id` (even with the same progress sender) is never deleted by a stale
    /// guard's drop.
    registration_id: u64,
    cancel_token: CancellationToken,
    progress_tx: mpsc::Sender<ProgramProgressEvent>,
}

impl ProgramExecutionObserver {
    /// Returns the cancellation token shared with the execution that owns this observer.
    pub fn cancel_token(&self) -> &CancellationToken {
        &self.cancel_token
    }

    fn try_send_progress(&self, event: ProgramProgressEvent) {
        let _ = self.progress_tx.try_send(event);
    }
}

/// Registry of live [`ProgramExecutionObserver`]s keyed by execution identity.
///
/// Injected into [`NativeLocalSandboxRuntime`] through
/// [`NativeLocalSandboxRuntime::with_program_observer_hub`] so the
/// [`SandboxRuntimePort`] contract stays untouched.
#[derive(Debug, Clone, Default)]
pub struct ProgramExecutionObserverHub {
    observers: Arc<std::sync::Mutex<HashMap<String, ProgramExecutionObserver>>>,
    next_registration_id: Arc<AtomicU64>,
}

impl ProgramExecutionObserverHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the observer for `execution_id`; the returned guard unregisters it on drop.
    ///
    /// Each registration receives a unique monotonic id. Re-registering the same
    /// `execution_id` replaces the entry, and only the guard whose id still matches the
    /// live entry removes it, so an older guard cannot delete a newer registration.
    pub fn register(
        &self,
        execution_id: impl Into<String>,
        cancel_token: CancellationToken,
        progress_tx: mpsc::Sender<ProgramProgressEvent>,
    ) -> ProgramExecutionObserverGuard {
        let execution_id = execution_id.into();
        let registration_id = self
            .next_registration_id
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        self.lock_observers().insert(
            execution_id.clone(),
            ProgramExecutionObserver {
                registration_id,
                cancel_token,
                progress_tx,
            },
        );
        ProgramExecutionObserverGuard {
            hub: self.clone(),
            execution_id,
            registration_id,
        }
    }

    /// Returns a cheap clone of the observer registered for `execution_id`, if any.
    pub fn observer(&self, execution_id: &str) -> Option<ProgramExecutionObserver> {
        self.lock_observers().get(execution_id).cloned()
    }

    pub fn is_registered(&self, execution_id: &str) -> bool {
        self.lock_observers().contains_key(execution_id)
    }

    pub fn len(&self) -> usize {
        self.lock_observers().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock_observers(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, ProgramExecutionObserver>> {
        self.observers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// RAII guard returned by [`ProgramExecutionObserverHub::register`].
///
/// The guard owns the registration id assigned at registration time; it only unregisters
/// the map entry that still carries that id.
#[derive(Debug)]
pub struct ProgramExecutionObserverGuard {
    hub: ProgramExecutionObserverHub,
    execution_id: String,
    registration_id: u64,
}

impl ProgramExecutionObserverGuard {
    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }
}

impl Drop for ProgramExecutionObserverGuard {
    fn drop(&mut self) {
        let mut observers = self.hub.lock_observers();
        // Only unregister the observer this guard created; a later registration for the
        // same execution id (even with the same progress sender) must not be removed by
        // a stale guard.
        if observers
            .get(&self.execution_id)
            .is_some_and(|observer| observer.registration_id == self.registration_id)
        {
            observers.remove(&self.execution_id);
        }
    }
}

const PROGRESS_LINE_MAX_BYTES: usize = 512;
/// v0.31.2: per-line staging cap while splitting `\r`/`\n` progress output so a
/// delimiter-less stream cannot grow the progress reader's memory without bound.
/// The captured output budget is unaffected.
const PROGRESS_LINE_STAGING_MAX_BYTES: usize = 4 * 1024;
const FIXED_PROGRAM_PROGRESS_BURST_LINES: f64 = 5.0;
const FIXED_PROGRAM_PROGRESS_REFILL_INTERVAL: Duration = Duration::from_millis(200);
/// v0.31.2: `OpaqueShell` / `ShellReadOnly` dual-stream progress shares one
/// token bucket across `stdout` and `stderr`.
const SHELL_PROGRESS_BURST_LINES: f64 = 8.0;
const SHELL_PROGRESS_REFILL_INTERVAL: Duration = Duration::from_millis(100);

/// Non-blocking token bucket: a burst of `burst` lines then one line per
/// `refill_interval`. Lines that arrive without a token are dropped instead of
/// delaying the output reader.
struct ProgressRateLimiter {
    tokens: f64,
    burst: f64,
    refill_interval: Duration,
    last_refill: Instant,
}

impl ProgressRateLimiter {
    fn new(now: Instant, burst: f64, refill_interval: Duration) -> Self {
        Self {
            tokens: burst,
            burst,
            refill_interval,
            last_refill: now,
        }
    }

    fn try_acquire(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last_refill);
        if !elapsed.is_zero() {
            self.tokens = (self.tokens
                + elapsed.as_secs_f64() / self.refill_interval.as_secs_f64())
            .min(self.burst);
            self.last_refill = now;
        }
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

fn progress_rate_limiter_for(operation: ProcessOperationKind, now: Instant) -> ProgressRateLimiter {
    match operation {
        ProcessOperationKind::FixedProgram => ProgressRateLimiter::new(
            now,
            FIXED_PROGRAM_PROGRESS_BURST_LINES,
            FIXED_PROGRAM_PROGRESS_REFILL_INTERVAL,
        ),
        _ => ProgressRateLimiter::new(
            now,
            SHELL_PROGRESS_BURST_LINES,
            SHELL_PROGRESS_REFILL_INTERVAL,
        ),
    }
}

/// Per-operation progress line framing (v0.31.2 spec §2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProgressLineConfig {
    /// Also split on bare `\r` (build-tool progress bars).
    split_on_carriage_return: bool,
    /// Cap the staged line so a delimiter-less stream cannot grow memory without
    /// bound. `None` keeps the historical unbounded staging (FixedProgram).
    max_line_bytes: Option<usize>,
}

impl ProgressLineConfig {
    fn for_operation(operation: ProcessOperationKind) -> Self {
        match operation {
            ProcessOperationKind::OpaqueShell | ProcessOperationKind::ShellReadOnly => Self {
                split_on_carriage_return: true,
                max_line_bytes: Some(PROGRESS_LINE_STAGING_MAX_BYTES),
            },
            // FixedProgram keeps its historical `\n`-only, uncapped staging: the
            // dual-stream `\r` framing + 4 KiB staging is scoped to shells by spec,
            // and cutting a line at 4 KiB could hide a long literal secret from
            // `redact_sensitive_bytes` before it is redacted.
            _ => Self {
                split_on_carriage_return: false,
                max_line_bytes: None,
            },
        }
    }
}

/// Splits raw output bytes into progress lines according to [`ProgressLineConfig`].
/// Bytes past the staging cap are dropped from the progress line only; the full
/// captured output is unaffected.
struct ProgressLineSplitter {
    config: ProgressLineConfig,
    line: Vec<u8>,
    /// True once bytes for the current line were dropped past `max_line_bytes`.
    line_truncated: bool,
}

impl ProgressLineSplitter {
    fn new(config: ProgressLineConfig) -> Self {
        Self {
            config,
            line: Vec::new(),
            line_truncated: false,
        }
    }

    fn push(&mut self, bytes: &[u8], mut on_line: impl FnMut(&[u8], bool)) {
        for &byte in bytes {
            let delimiter = byte == b'\n'
                || (byte == b'\r' && self.config.split_on_carriage_return);
            if delimiter {
                if !self.line.is_empty() {
                    on_line(&self.line, self.line_truncated);
                    self.line.clear();
                }
                self.line_truncated = false;
            } else if self
                .config
                .max_line_bytes
                .map_or(true, |cap| self.line.len() < cap)
            {
                self.line.push(byte);
            } else {
                self.line_truncated = true;
            }
        }
    }

    fn finish(&mut self, stream_truncated: bool, mut on_line: impl FnMut(&[u8], bool)) {
        if !self.line.is_empty() {
            on_line(&self.line, self.line_truncated || stream_truncated);
            self.line.clear();
        }
        self.line_truncated = false;
    }

    #[cfg(test)]
    fn buffered_len(&self) -> usize {
        self.line.len()
    }
}

struct StreamProgressContext {
    execution_id: String,
    stream: ProgramOutputStream,
    observer: ProgramExecutionObserver,
    resolved_secrets: Arc<Vec<(String, Zeroizing<String>)>>,
    env_values: BTreeMap<String, String>,
    started_at: Instant,
    limiter: Arc<std::sync::Mutex<ProgressRateLimiter>>,
    /// True when a configured literal secret/env value consists only of
    /// whitespace/control characters, so a blank line could still be matched by
    /// `redact_sensitive_bytes`. Keeps the blank-line pre-check exact.
    blank_line_may_contain_secret: bool,
}

impl StreamProgressContext {
    fn new(
        execution_id: String,
        stream: ProgramOutputStream,
        observer: ProgramExecutionObserver,
        resolved_secrets: Arc<Vec<(String, Zeroizing<String>)>>,
        env_values: BTreeMap<String, String>,
        started_at: Instant,
        limiter: Arc<std::sync::Mutex<ProgressRateLimiter>>,
    ) -> Self {
        let blank_line_may_contain_secret = resolved_secrets
            .iter()
            .any(|(_, value)| is_blank_or_control_text(value))
            || env_values
                .values()
                .any(|value| is_blank_or_control_text(value));
        Self {
            execution_id,
            stream,
            observer,
            resolved_secrets,
            env_values,
            started_at,
            limiter,
            blank_line_may_contain_secret,
        }
    }

    /// Redacts and control-cleans one complete output line with both layers
    /// (`redact_sensitive_bytes` then `redact_credential_text`), then
    /// rate-limits, UTF-8-safely truncates to 512 bytes and emits it. Never
    /// blocks: a full or closed progress channel drops the line instead of
    /// delaying the reader.
    ///
    /// v0.31.2 review issue 7: the rate-limiter token is acquired *before* the
    /// redaction/allocation work on the common path, so a child alternating
    /// `x\r` cannot force full redaction on segments that are almost all dropped.
    /// Whitespace/control-only lines are filtered first and never consume a
    /// token, preserving the historical blank-line semantics.
    fn emit_line(&mut self, line: &[u8], upstream_truncated: bool) {
        if line.is_empty() {
            return;
        }
        if !self.blank_line_may_contain_secret && is_blank_or_control_line(line) {
            return;
        }
        let now = Instant::now();
        if !self.blank_line_may_contain_secret
            && !self
                .limiter
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .try_acquire(now)
        {
            return;
        }
        let secret_values: Vec<&str> = self
            .resolved_secrets
            .iter()
            .map(|(_, value)| value.as_str())
            .collect();
        let line_redacted = redact_progress_line(line, &secret_values, &self.env_values);
        if line_redacted.trim().is_empty() {
            return;
        }
        if self.blank_line_may_contain_secret
            && !self
                .limiter
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .try_acquire(now)
        {
            return;
        }
        let elapsed_ms = now
            .saturating_duration_since(self.started_at)
            .as_millis()
            .min(u64::MAX as u128) as u64;
        self.observer.try_send_progress(
            ProgramProgressEvent::new(
                self.execution_id.clone(),
                elapsed_ms,
                truncate_progress_line(&line_redacted, upstream_truncated),
            )
            .with_stream(self.stream),
        );
    }
}

fn is_blank_or_control_text(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| ch.is_whitespace() || ch.is_control())
}

/// True when the byte slice is valid UTF-8 made up solely of whitespace/control
/// characters, which the progress pipeline would drop without emitting anything.
fn is_blank_or_control_line(line: &[u8]) -> bool {
    std::str::from_utf8(line).is_ok_and(is_blank_or_control_text)
}

/// Double-layer progress line redaction shared by fixed programs and shells:
/// literal secrets / proxy userinfo first, control-character cleanup with a
/// second literal pass, then domain credential redaction (`sk-` tokens, Bearer
/// values, presigned URL parameters and complete URL userinfo).
fn redact_progress_line(
    line: &[u8],
    secret_values: &[&str],
    env_values: &BTreeMap<String, String>,
) -> String {
    // Redact the raw line, then clean control characters and redact again: the
    // second pass prevents a control byte from hiding a plaintext secret that
    // becomes contiguous again once the control character is removed.
    let (raw_redacted, _) = redact_sensitive_bytes(line, secret_values, env_values);
    let cleaned: String = String::from_utf8_lossy(&raw_redacted)
        .chars()
        .filter(|ch| !ch.is_control())
        .collect();
    let (cleaned_redacted, _) =
        redact_sensitive_bytes(cleaned.as_bytes(), secret_values, env_values);
    let literal_redacted = String::from_utf8_lossy(&cleaned_redacted).into_owned();
    zen_agent_domain::redact_credential_text(&literal_redacted)
}

fn truncate_progress_line(line_redacted: &str, upstream_truncated: bool) -> String {
    let bytes = line_redacted.as_bytes();
    if !upstream_truncated && bytes.len() <= PROGRESS_LINE_MAX_BYTES {
        // Mirror `shell_output_offload::redact_shell_stream(text, truncated=false)`:
        // complete in-budget lines only get the complete-URL rule, never the
        // truncated-boundary userinfo cleanup.
        return line_redacted.to_owned();
    }
    let end = utf8_safe_head_end(bytes, PROGRESS_LINE_MAX_BYTES);
    let mut truncated = line_redacted[..end].to_owned();
    // Truncation (at 512 B, 4 KiB staging, or the capture budget) can land
    // inside a URL authority before the `@` that marks userinfo, which the
    // complete-URL rule cannot see.
    let boundary_cleaned = redact_truncated_url_userinfo(&truncated);
    if boundary_cleaned != truncated {
        truncated = boundary_cleaned;
        let end = utf8_safe_head_end(truncated.as_bytes(), PROGRESS_LINE_MAX_BYTES);
        truncated.truncate(end);
    }
    truncated
}

/// A truncated line can end inside a URL authority before the `@` that marks
/// userinfo (`https://user:pass`), which the complete-URL rule cannot see.
/// Only the trailing URL segment reaching EOF is considered, and only when it
/// looks like `user:pass` (authority-only, contains `:`).
fn redact_truncated_url_userinfo(text: &str) -> String {
    let Some(marker) = text.rfind("://") else {
        return text.to_owned();
    };
    let tail = &text[marker + 3..];
    if tail.is_empty() || tail.chars().any(char::is_whitespace) {
        return text.to_owned();
    }
    if tail.contains(['/', '?', '#', '@']) {
        return text.to_owned();
    }
    let Some(colon) = tail.find(':') else {
        return text.to_owned();
    };
    if colon == 0 || colon + 1 >= tail.len() {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut start = marker;
    while start > 0
        && (bytes[start - 1].is_ascii_alphanumeric()
            || matches!(bytes[start - 1], b'+' | b'-' | b'.'))
    {
        start -= 1;
    }
    if start == marker {
        return text.to_owned();
    }
    format!("{}://[REDACTED]", &text[..marker])
}

struct PreparedNativeLease {
    plan: SandboxExecutionPlan,
    working_directory: PathBuf,
    executable: PathBuf,
    running_pid: Option<u32>,
    terminated: bool,
}

/// Native local controlled executor implementing [`SandboxRuntimePort`] without Docker.
///
/// Only intended for `zen-personal` (`LocalDevSingleUser`) interactive turns;
/// `zen-team` (`TeamEnforced`) never wires this runtime.
pub struct NativeLocalSandboxRuntime {
    config: NativeLocalSandboxConfig,
    shell_executable: PathBuf,
    attestation: SandboxAttestation,
    leases: Arc<Mutex<HashMap<SandboxLeaseId, PreparedNativeLease>>>,
    program_registry: Option<Arc<dyn ProgramRegistryPort>>,
    secret_resolver: Option<Arc<dyn SecretResolutionPort>>,
    program_observer_hub: Option<Arc<ProgramExecutionObserverHub>>,
    graceful_interrupt_timeout: Duration,
}

impl NativeLocalSandboxRuntime {
    pub fn new(
        config: NativeLocalSandboxConfig,
        generation: BackendGeneration,
    ) -> std::result::Result<Self, SandboxRuntimeError> {
        if !matches!(
            config.backend,
            BackendKind::LinuxNative | BackendKind::WindowsNative
        ) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        let shell_executable = default_native_shell_executable();
        if !shell_executable.is_file() {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        let version = format!("native-local-v1/{}", std::env::consts::OS);
        let findings = native_local_attestation_findings(config.backend)?;
        let attestation = SandboxAttestation::new(
            config.backend,
            version,
            native_local_supported_controls(config.backend),
            None,
            generation,
            findings,
        )?;
        Ok(Self {
            config,
            shell_executable,
            attestation,
            leases: Arc::new(Mutex::new(HashMap::new())),
            program_registry: None,
            secret_resolver: None,
            program_observer_hub: None,
            graceful_interrupt_timeout: DEFAULT_GRACEFUL_INTERRUPT_TIMEOUT,
        })
    }

    pub fn with_program_runtime(
        mut self,
        program_registry: Arc<dyn ProgramRegistryPort>,
        secret_resolver: Arc<dyn SecretResolutionPort>,
    ) -> Self {
        self.program_registry = Some(program_registry);
        self.secret_resolver = Some(secret_resolver);
        self
    }

    /// Injects the process-wide [`ProgramExecutionObserverHub`] used to stream
    /// redacted `stderr` progress for managed `FixedProgram` runs.
    pub fn with_program_observer_hub(mut self, hub: Arc<ProgramExecutionObserverHub>) -> Self {
        self.program_observer_hub = Some(hub);
        self
    }

    /// Overrides how long a cancelled or timed-out fixed program is given to
    /// persist state and exit after the graceful interrupt before the process
    /// tree is force-killed (default 2500ms).
    pub fn with_graceful_interrupt_timeout(mut self, timeout: Duration) -> Self {
        self.graceful_interrupt_timeout = timeout;
        self
    }

    pub fn attestation(&self) -> &SandboxAttestation {
        &self.attestation
    }

    pub fn backend(&self) -> BackendKind {
        self.config.backend
    }

    fn verify_and_resolve_paths(
        &self,
        plan: &SandboxExecutionPlan,
    ) -> std::result::Result<(PathBuf, PathBuf, PathBuf), SandboxRuntimeError> {
        let auth_raw = PathBuf::from(plan.authorization_root().display_path());
        let work_raw = PathBuf::from(plan.working_directory().display_path());
        let exec_raw = PathBuf::from(plan.executable().display_path());

        let auth_canonical = std::fs::canonicalize(&auth_raw)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::FilesystemEscape))?;
        let work_canonical = std::fs::canonicalize(&work_raw)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::FilesystemEscape))?;
        if !work_canonical.starts_with(&auth_canonical) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::FilesystemEscape,
            ));
        }
        let exec_canonical = match plan.process().operation {
            ProcessOperationKind::OpaqueShell | ProcessOperationKind::ShellReadOnly => {
                let exec_canonical = std::fs::canonicalize(&exec_raw).map_err(|_| {
                    SandboxRuntimeError::from_code(SandboxErrorCode::ResourceIdentityChanged)
                })?;
                let expected_shell =
                    std::fs::canonicalize(&self.shell_executable).map_err(|_| {
                        SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable)
                    })?;
                if exec_canonical != expected_shell {
                    return Err(SandboxRuntimeError::from_code(
                        SandboxErrorCode::CapabilityMismatch,
                    ));
                }
                exec_canonical
            }
            ProcessOperationKind::FixedProgram => {
                let exec_meta = std::fs::symlink_metadata(&exec_raw).map_err(|_| {
                    SandboxRuntimeError::from_code(SandboxErrorCode::ResourceIdentityChanged)
                })?;
                if is_native_symlink_or_reparse(&exec_meta) || !exec_meta.is_file() {
                    return Err(SandboxRuntimeError::from_code(
                        SandboxErrorCode::ResourceIdentityChanged,
                    ));
                }
                std::fs::canonicalize(&exec_raw).map_err(|_| {
                    SandboxRuntimeError::from_code(SandboxErrorCode::ResourceIdentityChanged)
                })?
            }
            _ => {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::CapabilityMismatch,
                ));
            }
        };

        // Re-verify platform resource identities against the approved plan.
        for (path, binding) in [
            (&auth_canonical, plan.authorization_root()),
            (&work_canonical, plan.working_directory()),
            (&exec_canonical, plan.executable()),
        ] {
            let observed =
                inspect_native_resource_identity(path, self.config.backend).map_err(|_| {
                    SandboxRuntimeError::from_code(SandboxErrorCode::ResourceIdentityChanged)
                })?;
            if &observed != binding.resource_identity() {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::ResourceIdentityChanged,
                ));
            }
        }
        Ok((auth_canonical, work_canonical, exec_canonical))
    }

    fn build_scrubbed_env(
        plan: &SandboxExecutionPlan,
        scratch_dir: &Path,
    ) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        #[cfg(unix)]
        {
            env.insert("PATH".to_owned(), MINIMAL_UNIX_PATH.to_owned());
            env.insert("LANG".to_owned(), "C.UTF-8".to_owned());
            env.insert("LC_ALL".to_owned(), "C.UTF-8".to_owned());
            env.insert(
                "HOME".to_owned(),
                scratch_dir.to_string_lossy().into_owned(),
            );
            env.insert(
                "TMPDIR".to_owned(),
                scratch_dir.to_string_lossy().into_owned(),
            );
        }
        #[cfg(windows)]
        {
            if let Ok(sysroot) = std::env::var("SystemRoot") {
                let path_val = format!(r"{sysroot}\System32;{sysroot}");
                env.insert("SystemRoot".to_owned(), sysroot);
                env.insert("PATH".to_owned(), path_val);
            }
            if let Ok(comspec) = std::env::var("COMSPEC") {
                env.insert("COMSPEC".to_owned(), comspec);
            }
            // Pin PATHEXT so cmd.exe cannot resolve workspace shadows outside
            // the four extensions checked by the read-only hijack guard.
            env.insert(
                "PATHEXT".to_owned(),
                ".COM;.EXE;.BAT;.CMD".to_owned(),
            );
            for win_key in ["WINDIR", "SystemDrive"] {
                if let Ok(val) = std::env::var(win_key) {
                    env.insert(win_key.to_owned(), val);
                }
            }
            let scratch = scratch_dir.to_string_lossy().into_owned();
            env.insert("TEMP".to_owned(), scratch.clone());
            env.insert("TMP".to_owned(), scratch.clone());
            env.insert("USERPROFILE".to_owned(), scratch);
        }
        // Only copy explicitly allowlisted non-secret env vars if requested by plan.
        for name in plan.environment().variable_names() {
            if is_sensitive_env_name(name)
                || plan.environment_values().contains_key(name)
                || plan.environment().secret_references().contains(name)
            {
                continue;
            }
            if let Ok(val) = std::env::var(name) {
                env.insert(name.clone(), val);
            }
        }
        for (name, val) in plan.environment_values() {
            if !plan.environment().secret_references().contains(name) {
                env.insert(name.clone(), val.clone());
            }
        }
        env
    }

    async fn resolve_program_registration(
        &self,
        plan: &SandboxExecutionPlan,
        exec_canonical: &Path,
    ) -> std::result::Result<ProgramRegistration, SandboxRuntimeError> {
        let Some(registry) = &self.program_registry else {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::CapabilityMismatch,
            ));
        };
        let exec_display = normalize_native_display_path(exec_canonical);
        let plan_digest = plan.executable().resource_identity().content_digest();
        let Some(program_id) = plan
            .tool_name()
            .strip_prefix("native.program.run:")
            .and_then(|rest| rest.strip_suffix(":read").or_else(|| rest.strip_suffix(":write")))
            .filter(|id| !id.is_empty())
        else {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::CapabilityMismatch,
            ));
        };
        let candidate = registry
            .get_program(program_id)
            .await
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
        let Some(registration) = candidate else {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::CapabilityMismatch,
            ));
        };
        if registration.executable != exec_display
            || plan_digest != Some(&registration.executable_sha256)
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::CapabilityMismatch,
            ));
        }
        Ok(registration)
    }
}

fn is_native_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn is_sensitive_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("API_KEY")
        || upper.contains("SECRET")
        || upper.contains("TOKEN")
        || upper.contains("PASSWORD")
        || upper.contains("CREDENTIAL")
        || upper.contains("PRIVATE")
        || upper.starts_with("ZEN_AGENT_")
        || upper.starts_with("AWS_")
        || upper.starts_with("OPENAI_")
        || upper.starts_with("ANTHROPIC_")
}

const REDACTED_MARKER: &[u8] = b"[REDACTED]";

fn utf8_char_expected_width(lead: u8) -> usize {
    if lead & 0x80 == 0 {
        1
    } else if lead & 0xE0 == 0xC0 {
        2
    } else if lead & 0xF0 == 0xE0 {
        3
    } else if lead & 0xF8 == 0xF0 {
        4
    } else {
        1
    }
}

fn utf8_safe_head_end(bytes: &[u8], limit: usize) -> usize {
    if bytes.len() <= limit {
        return bytes.len();
    }
    let mut end = limit;
    if end > 0 {
        let mut char_start = end - 1;
        let mut backed = 0;
        while char_start > 0 && (bytes[char_start] & 0xC0) == 0x80 && backed < 3 {
            char_start -= 1;
            backed += 1;
        }
        let width = utf8_char_expected_width(bytes[char_start]);
        if char_start + width > end {
            end = char_start;
        }
    }
    let scan_from = end.saturating_sub(REDACTED_MARKER.len() - 1);
    for pos in scan_from..end {
        if bytes.len() >= pos + REDACTED_MARKER.len()
            && &bytes[pos..pos + REDACTED_MARKER.len()] == REDACTED_MARKER
            && pos + REDACTED_MARKER.len() > end
        {
            end = pos;
            break;
        }
    }
    end
}

fn utf8_safe_tail_start(bytes: &[u8], max_len: usize) -> usize {
    if bytes.len() <= max_len {
        return 0;
    }
    let mut start = bytes.len() - max_len;
    let mut skipped = 0;
    while start < bytes.len() && (bytes[start] & 0xC0) == 0x80 && skipped < 3 {
        start += 1;
        skipped += 1;
    }
    let scan_from = start.saturating_sub(REDACTED_MARKER.len() - 1);
    for pos in scan_from..start {
        if bytes.len() >= pos + REDACTED_MARKER.len()
            && &bytes[pos..pos + REDACTED_MARKER.len()] == REDACTED_MARKER
            && pos + REDACTED_MARKER.len() > start
        {
            start = pos + REDACTED_MARKER.len();
            break;
        }
    }
    start.min(bytes.len())
}

fn cap_redacted_streams(
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    max_total: usize,
) -> (Vec<u8>, Vec<u8>) {
    if stdout.len() + stderr.len() <= max_total {
        return (stdout, stderr);
    }
    let stderr_quota = if stderr.is_empty() {
        0
    } else {
        stderr
            .len()
            .min((max_total / 4).max(12.min(max_total / 2)))
            .min(2048)
    };
    let stderr_start = utf8_safe_tail_start(&stderr, stderr_quota);
    let capped_stderr = stderr[stderr_start..].to_vec();
    let stdout_quota = max_total.saturating_sub(capped_stderr.len());
    let stdout_end = utf8_safe_head_end(&stdout, stdout_quota);
    let capped_stdout = stdout[..stdout_end].to_vec();
    (capped_stdout, capped_stderr)
}

#[cfg(unix)]
fn terminate_process_group(pid: u32) {
    if pid <= 1 || pid > libc::pid_t::MAX as u32 {
        return;
    }
    let pgid = -(pid as libc::pid_t);
    let term_rc = unsafe { libc::kill(pgid, libc::SIGTERM) };
    if term_rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
        // Process group is already empty; avoid unnecessary 150ms sleep on clean exit.
        return;
    }
    std::thread::sleep(Duration::from_millis(150));
    unsafe {
        libc::kill(pgid, libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn terminate_process_group(_pid: u32) {}

/// Delivers the first-phase (graceful) interrupt to the process group led by `pid`.
///
/// The child is spawned as its own process-group leader — `setpgid(0, 0)` on Unix
/// and `CREATE_NEW_PROCESS_GROUP` on Windows — so the signal reaches the child and
/// its descendants without touching the parent service itself.
fn send_graceful_interrupt(pid: u32) {
    #[cfg(unix)]
    {
        if pid <= 1 || pid > libc::pid_t::MAX as u32 {
            return;
        }
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGINT);
        }
    }
    #[cfg(windows)]
    {
        windows_job::send_console_ctrl_break(pid);
    }
}

/// Trigger that ended the first wait phase of a one-shot execution.
enum OneShotWaitOutcome {
    Exited(std::io::Result<std::process::ExitStatus>),
    TimedOut,
    Cancelled,
}

#[cfg(windows)]
mod windows_job {
    use std::ffi::c_void;

    type Handle = *mut c_void;

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const CTRL_BREAK_EVENT: u32 = 1;

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *const c_void, lp_name: *const u16) -> Handle;
        fn SetInformationJobObject(
            h_job: Handle,
            job_object_information_class: u32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: Handle, h_process: Handle) -> i32;
        fn TerminateJobObject(h_job: Handle, u_exit_code: u32) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
        fn GenerateConsoleCtrlEvent(dw_ctrl_event: u32, dw_process_group_id: u32) -> i32;
        fn GetConsoleProcessList(lpdw_process_list: *mut u32, dw_process_count: u32) -> u32;
    }

    /// Whether the current service process is attached to a console. A child that
    /// inherits the console is required for `GenerateConsoleCtrlEvent` to reach it.
    /// `GetConsoleProcessList` also reports consoles without a window (ConPTY), so it
    /// is preferred over `GetConsoleWindow` for this capability check.
    pub(super) fn current_process_has_console() -> bool {
        let mut process_ids = [0u32; 2];
        unsafe { GetConsoleProcessList(process_ids.as_mut_ptr(), process_ids.len() as u32) > 0 }
    }

    /// Sends `CTRL_BREAK_EVENT` to one process group. `CTRL_C_EVENT` cannot be
    /// limited to a group, so break is the only console control that is safe to
    /// target at a single managed child.
    pub(super) fn send_console_ctrl_break(process_group_id: u32) {
        unsafe {
            GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, process_group_id);
        }
    }

    pub(super) struct WindowsJobGuard {
        handle: Handle,
    }

    // SAFETY: Win32 Job Object handles are kernel handles safe to send across threads.
    unsafe impl Send for WindowsJobGuard {}

    impl WindowsJobGuard {
        pub(super) fn create_and_assign(process_handle: Handle) -> Option<Self> {
            if process_handle.is_null() {
                return None;
            }
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job.is_null() {
                return None;
            }
            let mut info = JobObjectExtendedLimitInformation::default();
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set_ok = unsafe {
                SetInformationJobObject(
                    job,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                    std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
                )
            };
            if set_ok == 0 {
                unsafe { CloseHandle(job) };
                return None;
            }
            let assign_ok = unsafe { AssignProcessToJobObject(job, process_handle) };
            if assign_ok == 0 {
                unsafe { CloseHandle(job) };
                return None;
            }
            Some(Self { handle: job })
        }

        pub(super) fn terminate(&self) {
            unsafe {
                TerminateJobObject(self.handle, 124);
            }
        }
    }

    impl Drop for WindowsJobGuard {
        fn drop(&mut self) {
            unsafe {
                TerminateJobObject(self.handle, 124);
                CloseHandle(self.handle);
            }
        }
    }
}

/// Atomically reserves up to `requested` bytes from the shared `stdout`/`stderr`
/// output budget, marking the capture truncated when the budget is exhausted or
/// only partially available. Returns the number of bytes the caller may store.
fn consume_output_budget(
    budget_remaining: &AtomicUsize,
    truncated: &AtomicBool,
    requested: usize,
) -> usize {
    let mut rem = budget_remaining.load(Ordering::Acquire);
    loop {
        if rem == 0 {
            truncated.store(true, Ordering::Release);
            return 0;
        }
        let take = requested.min(rem);
        match budget_remaining.compare_exchange_weak(
            rem,
            rem - take,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                if take < requested {
                    truncated.store(true, Ordering::Release);
                }
                return take;
            }
            Err(actual) => rem = actual,
        }
    }
}

/// Computes the effective wall-clock deadline for one one-shot activation.
///
/// v0.31.2: `OpaqueShell` plans may request up to `SHELL_MAX_TIMEOUT_SECS` (600s)
/// only when the operator's configured timeout is at least the historical 120s
/// default; a stricter operator profile is never widened. `ShellReadOnly` stays
/// capped at the domain 120s ceiling, and every other operation keeps the
/// historical `config.timeout` ceiling.
fn effective_wall_clock(
    operation: ProcessOperationKind,
    plan_wall_clock_ms: u64,
    config_timeout: Duration,
) -> Duration {
    let plan_wall_clock = Duration::from_millis(plan_wall_clock_ms);
    let ceiling = match operation {
        ProcessOperationKind::OpaqueShell
            if config_timeout >= Duration::from_secs(DEFAULT_NATIVE_TIMEOUT_SECS) =>
        {
            config_timeout.max(Duration::from_secs(
                zen_agent_domain::SHELL_MAX_TIMEOUT_SECS,
            ))
        }
        ProcessOperationKind::ShellReadOnly => config_timeout.min(Duration::from_secs(
            zen_agent_domain::SHELL_DEFAULT_TIMEOUT_SECS,
        )),
        _ => config_timeout,
    };
    plan_wall_clock
        .min(ceiling)
        .max(Duration::from_secs(1))
}

async fn read_bounded_stream<R: AsyncRead + Unpin>(
    mut reader: R,
    budget_remaining: Arc<AtomicUsize>,
    truncated: Arc<AtomicBool>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                let take = consume_output_budget(&budget_remaining, &truncated, n);
                out.extend_from_slice(&buf[..take]);
            }
            Err(_) => break,
        }
    }
    out
}

/// Reads bounded output exactly like [`read_bounded_stream`] (same shared budget
/// and truncation semantics) while streaming framed progress lines through
/// [`StreamProgressContext`]. The full bytes still flow into `out`, so progress
/// staging never affects the captured output.
async fn read_bounded_stream_with_progress<R: AsyncRead + Unpin>(
    mut reader: R,
    budget_remaining: Arc<AtomicUsize>,
    truncated: Arc<AtomicBool>,
    mut progress: StreamProgressContext,
    line_config: ProgressLineConfig,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut splitter = ProgressLineSplitter::new(line_config);
    let mut stream_truncated_for_progress = false;
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                let take = consume_output_budget(&budget_remaining, &truncated, n);
                out.extend_from_slice(&buf[..take]);
                if line_config.max_line_bytes.is_some() {
                    // Shell progress lines are already bounded by the 4 KiB
                    // staging cap and rate limiter, so keep streaming progress
                    // even after the 4 MiB output-capture budget is exhausted.
                    splitter.push(&buf[..n], |line, line_truncated| {
                        progress.emit_line(line, line_truncated)
                    });
                } else {
                    if take < n {
                        stream_truncated_for_progress = true;
                    }
                    splitter.push(&buf[..take], |line, line_truncated| {
                        progress.emit_line(line, line_truncated)
                    });
                }
            }
            Err(_) => {
                stream_truncated_for_progress = true;
                break;
            }
        }
    }
    splitter.finish(stream_truncated_for_progress, |line, line_truncated| {
        progress.emit_line(line, line_truncated)
    });
    out
}

#[async_trait]
impl SandboxRuntimePort for NativeLocalSandboxRuntime {
    async fn probe(
        &self,
        _request: SandboxProbeRequest,
    ) -> std::result::Result<SandboxAttestation, SandboxRuntimeError> {
        if !self.shell_executable.is_file() {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        Ok(self.attestation.clone())
    }

    async fn prepare(
        &self,
        plan: SandboxExecutionPlan,
        request: SandboxPrepareRequest,
    ) -> std::result::Result<SandboxLease, SandboxRuntimeError> {
        self.attestation.verify_plan(&plan)?;
        if plan.backend() != self.config.backend
            || !matches!(
                plan.process().operation,
                ProcessOperationKind::OpaqueShell
                    | ProcessOperationKind::ShellReadOnly
                    | ProcessOperationKind::FixedProgram
            )
            || plan.process().mode != ExecutionMode::OneShot
            || !matches!(
                plan.origin(),
                ExecutionOrigin::LocalInteractive | ExecutionOrigin::Acp
            )
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::CapabilityMismatch,
            ));
        }

        let (_authorization_root, working_directory, executable) =
            self.verify_and_resolve_paths(&plan)?;

        if plan.process().operation == ProcessOperationKind::FixedProgram {
            if !plan.environment().secret_references().is_empty() && self.secret_resolver.is_none()
            {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::CapabilityMismatch,
                ));
            }
            let registration = self
                .resolve_program_registration(&plan, &executable)
                .await?;
            for secret_var in plan.environment().secret_references() {
                if !registration.secret_env.contains_key(secret_var) {
                    return Err(SandboxRuntimeError::from_code(
                        SandboxErrorCode::CapabilityMismatch,
                    ));
                }
            }
        }

        let prepared_resources = plan
            .approved_resource_bindings()
            .into_iter()
            .enumerate()
            .map(|(index, binding)| {
                PreparedResourceBinding::new(binding.clone(), format!("native-res-{index}"))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let artifact_identity =
            SandboxArtifactIdentity::parse(format!("native-lease-{}", request.lease_id()))?;
        let evidence = PreparedSandboxEvidence::new(
            &plan,
            &self.attestation,
            request,
            artifact_identity,
            Vec::new(),
            prepared_resources,
        )?;
        let lease = SandboxLease::prepared(evidence);

        self.leases.lock().await.insert(
            lease.lease_id().clone(),
            PreparedNativeLease {
                plan,
                working_directory,
                executable,
                running_pid: None,
                terminated: false,
            },
        );
        Ok(lease)
    }

    async fn activate_one_shot(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> std::result::Result<SandboxExecResult, SandboxRuntimeError> {
        lease.authorize_activation(ExecutionMode::OneShot, &request)?;
        let (plan, working_directory, executable) = {
            let guard = self.leases.lock().await;
            let entry = guard.get(lease.lease_id()).ok_or_else(|| {
                SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid)
            })?;
            if entry.terminated {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::LeaseStateInvalid,
                ));
            }
            (
                entry.plan.clone(),
                entry.working_directory.clone(),
                entry.executable.clone(),
            )
        };

        let effective_max_input = self
            .config
            .max_input_bytes
            .min(plan.resources().max_input_bytes());
        if request.stdin().len() as u64 > effective_max_input {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::OutputLimitExceeded,
            ));
        }

        let argv = request.argv();
        if argv.is_empty()
            || (matches!(
                plan.process().operation,
                ProcessOperationKind::OpaqueShell | ProcessOperationKind::ShellReadOnly
            ) && argv.len() < 2)
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        let args = &argv[1..];

        let resolved_secrets: Vec<(String, Zeroizing<String>)> =
            if plan.process().operation == ProcessOperationKind::FixedProgram
                && !plan.environment().secret_references().is_empty()
            {
                let registration = self
                    .resolve_program_registration(&plan, &executable)
                    .await?;
                let Some(resolver) = &self.secret_resolver else {
                    return Err(SandboxRuntimeError::from_code(
                        SandboxErrorCode::CapabilityMismatch,
                    ));
                };
                let mut pairs =
                    Vec::with_capacity(plan.environment().secret_references().len());
                for env_var_name in plan.environment().secret_references() {
                    let Some(secret_ref) = registration.secret_env.get(env_var_name) else {
                        return Err(SandboxRuntimeError::from_code(
                            SandboxErrorCode::CapabilityMismatch,
                        ));
                    };
                    let secret_value = resolver.resolve_secret(secret_ref).await.map_err(|_| {
                        SandboxRuntimeError::new(
                            SandboxErrorCode::BackendUnavailable,
                            format!("program.secret_unavailable: {secret_ref}"),
                        )
                        .expect("valid fixed-program secret error detail")
                    })?;
                    pairs.push((env_var_name.clone(), secret_value));
                }
                pairs
            } else {
                Vec::new()
            };
        // Shared with the streaming `stderr` task so progress redaction never duplicates secrets.
        let resolved_secrets = Arc::new(resolved_secrets);

        // Final TOCTOU re-check immediately before spawning child process.
        let (re_auth, re_work, re_exec) = self.verify_and_resolve_paths(&plan)?;
        if re_work != working_directory || re_exec != executable || !re_work.starts_with(&re_auth) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ResourceIdentityChanged,
            ));
        }
        let observed_bindings: Vec<ResourceBinding> = vec![
            plan.authorization_root().clone(),
            plan.working_directory().clone(),
            plan.executable().clone(),
        ];
        let mut unique_observed = Vec::new();
        for binding in observed_bindings {
            if !unique_observed.contains(&binding) {
                unique_observed.push(binding);
            }
        }
        lease
            .prepared_evidence()
            .revalidate_resources(&unique_observed)?;

        let scratch_dir = ScratchDir::create()
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?;
        let scrubbed_env = Self::build_scrubbed_env(&plan, scratch_dir.path());

        let wall_clock = effective_wall_clock(
            plan.process().operation,
            plan.resources().wall_clock_ms(),
            self.config.timeout,
        );

        let mut cmd = tokio::process::Command::new(&executable);
        cmd.args(args)
            .current_dir(&working_directory)
            .env_clear()
            .envs(&scrubbed_env)
            .envs(
                resolved_secrets
                    .iter()
                    .map(|(key, val)| (key.as_str(), val.as_str())),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(unix)]
        {
            let cpu_limit_secs = wall_clock.as_secs().saturating_add(5);
            let default_fsize = plan
                .resources()
                .scratch_bytes()
                .max(plan.resources().max_output_bytes())
                .max(16 * 1024 * 1024);
            let fsize_limit = plan
                .resources()
                .max_file_size_bytes()
                .unwrap_or(default_fsize);
            unsafe {
                cmd.pre_exec(move || {
                    if libc::setpgid(0, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    #[cfg(target_os = "linux")]
                    {
                        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                    }
                    let mut current_cpu = libc::rlimit {
                        rlim_cur: 0,
                        rlim_max: 0,
                    };
                    if libc::getrlimit(libc::RLIMIT_CPU, &mut current_cpu) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let desired = (cpu_limit_secs as libc::rlim_t).min(current_cpu.rlim_max);
                    let cpu = libc::rlimit {
                        rlim_cur: desired,
                        rlim_max: desired,
                    };
                    if libc::setrlimit(libc::RLIMIT_CPU, &cpu) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let mut current_fsize = libc::rlimit {
                        rlim_cur: 0,
                        rlim_max: 0,
                    };
                    if libc::getrlimit(libc::RLIMIT_FSIZE, &mut current_fsize) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let desired = (fsize_limit as libc::rlim_t).min(current_fsize.rlim_max);
                    let fsize = libc::rlimit {
                        rlim_cur: desired,
                        rlim_max: desired,
                    };
                    if libc::setrlimit(libc::RLIMIT_FSIZE, &fsize) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        #[cfg(windows)]
        {
            // CREATE_NEW_PROCESS_GROUP makes the child pid its process-group id so a
            // graceful CTRL_BREAK_EVENT reaches only this execution. CREATE_NO_WINDOW
            // is retained only when the service has no console to share: a console-less
            // child cannot receive console control events, so sharing is required for
            // the graceful phase to work at all.
            let mut creation_flags = 0x0000_0200u32;
            if !windows_job::current_process_has_console() {
                creation_flags |= 0x0800_0000;
            }
            cmd.creation_flags(creation_flags);
        }

        let mut child = cmd
            .spawn()
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::StartAmbiguous))?;
        #[cfg(windows)]
        let windows_job_guard = child
            .raw_handle()
            .and_then(|handle| windows_job::WindowsJobGuard::create_and_assign(handle));
        let child_pid = child.id();
        lease.mark_running()?;
        if let Some(entry) = self.leases.lock().await.get_mut(lease.lease_id()) {
            entry.running_pid = child_pid;
        }

        // A fixed program may request a larger capture budget (up to 16 MiB) so
        // redacted offload can persist the full output; generic opaque shells
        // may request up to the 4 MiB shell-offload capture ceiling. Every other
        // process operation stays capped by the host configuration.
        let capture_ceiling = match plan.process().operation {
            ProcessOperationKind::FixedProgram => self
                .config
                .max_output_bytes
                .max(MAX_FIXED_PROGRAM_OFFLOAD_OUTPUT_BYTES),
            ProcessOperationKind::OpaqueShell | ProcessOperationKind::ShellReadOnly => self
                .config
                .max_output_bytes
                .max(zen_agent_domain::SHELL_OFFLOAD_OUTPUT_MAX_BYTES),
            _ => self.config.max_output_bytes,
        };
        let authorized_max_output = request
            .max_output_bytes()
            .min(capture_ceiling)
            .max(1);
        let overlap_headroom = if plan.process().operation == ProcessOperationKind::FixedProgram {
            let secret_values: Vec<&str> = resolved_secrets
                .iter()
                .map(|(_, val)| val.as_str())
                .collect();
            max_redaction_needle_len(&secret_values, plan.environment_values()).min(4096)
        } else {
            0
        };
        let budget = Arc::new(AtomicUsize::new(
            (authorized_max_output as usize).saturating_add(overlap_headroom),
        ));
        let truncated = Arc::new(AtomicBool::new(false));

        let started_at = Instant::now();
        let operation = plan.process().operation;
        let observer = if matches!(
            operation,
            ProcessOperationKind::FixedProgram
                | ProcessOperationKind::OpaqueShell
                | ProcessOperationKind::ShellReadOnly
        ) {
            self.program_observer_hub
                .as_ref()
                .and_then(|hub| hub.observer(&plan.execution_id().to_string()))
        } else {
            None
        };
        // Task 5 registers the token next to the progress sink; Task 6 makes it the
        // authoritative cancellation signal for the running one-shot execution.
        let cancel_token = observer
            .as_ref()
            .map(|observer| observer.cancel_token().clone());
        // v0.31.2: `OpaqueShell` / `ShellReadOnly` stream redacted, rate-limited
        // progress from both `stdout` and `stderr` through one shared token bucket
        // (8 / 100ms). Fixed programs keep their historical stderr-only 5 / 200ms.
        let stream_shell_progress = matches!(
            operation,
            ProcessOperationKind::OpaqueShell | ProcessOperationKind::ShellReadOnly
        );
        let progress_limiter = Arc::new(std::sync::Mutex::new(progress_rate_limiter_for(
            operation,
            Instant::now(),
        )));
        let progress_context = |stream: ProgramOutputStream| {
            observer.as_ref().map(|observer| {
                StreamProgressContext::new(
                    plan.execution_id().to_string(),
                    stream,
                    observer.clone(),
                    resolved_secrets.clone(),
                    plan.environment_values().clone(),
                    started_at,
                    progress_limiter.clone(),
                )
            })
        };
        let stdout_progress = if stream_shell_progress {
            progress_context(ProgramOutputStream::Stdout)
        } else {
            None
        };
        let stderr_progress = progress_context(ProgramOutputStream::Stderr);
        let line_config = ProgressLineConfig::for_operation(operation);
        let stdout_handle = child.stdout.take().map(|out| match stdout_progress {
            Some(progress) => tokio::spawn(read_bounded_stream_with_progress(
                out,
                budget.clone(),
                truncated.clone(),
                progress,
                line_config,
            )),
            None => {
                tokio::spawn(read_bounded_stream(out, budget.clone(), truncated.clone()))
            }
        });
        let stderr_handle = child.stderr.take().map(|err| match stderr_progress {
            Some(progress) => tokio::spawn(read_bounded_stream_with_progress(
                err,
                budget.clone(),
                truncated.clone(),
                progress,
                line_config,
            )),
            None => {
                tokio::spawn(read_bounded_stream(err, budget.clone(), truncated.clone()))
            }
        });

        let stdin_bytes = request.stdin().to_vec();
        let stdin_handle = child.stdin.take().map(|mut stdin| {
            tokio::spawn(async move {
                if !stdin_bytes.is_empty() {
                    let _ = stdin.write_all(&stdin_bytes).await;
                }
                let _ = stdin.shutdown().await;
            })
        });

        // Wait for natural exit while staying responsive to the wall-clock deadline
        // and to the execution's observer cancellation token.
        let wait_outcome = {
            let cancel_token = cancel_token.clone();
            tokio::select! {
                biased;
                status = child.wait() => OneShotWaitOutcome::Exited(status),
                _ = tokio::time::sleep(wall_clock) => OneShotWaitOutcome::TimedOut,
                _ = async move {
                    match cancel_token {
                        Some(token) => token.cancelled().await,
                        None => std::future::pending::<()>().await,
                    }
                } => OneShotWaitOutcome::Cancelled,
            }
        };
        let kill_tree = plan.process().kill_process_tree;
        let (exit_code, timed_out, interrupted, force_killed) = match wait_outcome {
            OneShotWaitOutcome::Exited(Ok(status)) => {
                (status.code().unwrap_or(-1), false, false, false)
            }
            OneShotWaitOutcome::Exited(Err(_)) => (-1, false, false, false),
            interrupted_outcome => {
                let (timed_out, interrupted) = match interrupted_outcome {
                    OneShotWaitOutcome::TimedOut => (true, false),
                    OneShotWaitOutcome::Cancelled => (false, true),
                    OneShotWaitOutcome::Exited(_) => {
                        unreachable!("exited outcome handled above")
                    }
                };
                // Phase 1: ask the child to persist state and exit on its own, then
                // wait up to the configured grace period for it to do so.
                let graceful_exit = match child_pid {
                    Some(pid) => {
                        send_graceful_interrupt(pid);
                        match tokio::time::timeout(
                            self.graceful_interrupt_timeout,
                            child.wait(),
                        )
                        .await
                        {
                            Ok(Ok(status)) => Some(status.code().unwrap_or(-1)),
                            Ok(Err(_)) => Some(-1),
                            Err(_) => None,
                        }
                    }
                    None => None,
                };
                match (graceful_exit, timed_out) {
                    // Wall-clock expiry keeps the historical timeout contract even
                    // when the child reacts to the graceful interrupt in time.
                    (Some(_), true) => (124, true, false, false),
                    // Cancellation preserves the child's own graceful exit code.
                    (Some(code), false) => (code, false, true, false),
                    // Phase 2: the grace period expired; force kill the process tree.
                    (None, _) => {
                        #[cfg(windows)]
                        if let Some(ref job) = windows_job_guard {
                            job.terminate();
                        }
                        if let Some(pid) = child_pid {
                            let _ = tokio::task::spawn_blocking(move || {
                                terminate_process_group(pid)
                            })
                            .await;
                        }
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        (if timed_out { 124 } else { 130 }, timed_out, interrupted, true)
                    }
                }
            }
        };

        // Ensure no background child processes outlive the one-shot execution even on a
        // natural or graceful exit; a force kill already removed the whole tree.
        if !force_killed && kill_tree {
            #[cfg(windows)]
            if let Some(ref job) = windows_job_guard {
                job.terminate();
            }
            if let Some(pid) = child_pid {
                let _ = tokio::task::spawn_blocking(move || terminate_process_group(pid)).await;
            }
        }
        #[cfg(windows)]
        drop(windows_job_guard);

        if let Some(handle) = stdin_handle {
            handle.abort();
        }

        let drain_timeout = Duration::from_millis(500);
        let stdout = match stdout_handle {
            Some(mut handle) => match tokio::time::timeout(drain_timeout, &mut handle).await {
                Ok(Ok(bytes)) => bytes,
                _ => {
                    handle.abort();
                    Vec::new()
                }
            },
            None => Vec::new(),
        };
        let mut stderr = match stderr_handle {
            Some(mut handle) => match tokio::time::timeout(drain_timeout, &mut handle).await {
                Ok(Ok(bytes)) => bytes,
                _ => {
                    handle.abort();
                    Vec::new()
                }
            },
            None => Vec::new(),
        };
        if timed_out {
            let notice = b"\n[zen-personal native sandbox] command timed out and process group was terminated";
            let rem = budget.load(Ordering::Acquire);
            if rem > 0 {
                let take = notice.len().min(rem);
                stderr.extend_from_slice(&notice[..take]);
            } else {
                truncated.store(true, Ordering::Release);
            }
        }

        if let Some(entry) = self.leases.lock().await.get_mut(lease.lease_id()) {
            entry.running_pid = None;
            entry.terminated = true;
        }
        let _ = lease.mark_terminated();
        drop(scratch_dir);

        let (stdout, stderr, redacted_secret_count) =
            if plan.process().operation == ProcessOperationKind::FixedProgram {
                let secret_values: Vec<&str> = resolved_secrets
                    .iter()
                    .map(|(_, val)| val.as_str())
                    .collect();
                let (redacted_stdout, stdout_redactions) =
                    redact_sensitive_bytes(&stdout, &secret_values, plan.environment_values());
                let (redacted_stderr, stderr_redactions) =
                    redact_sensitive_bytes(&stderr, &secret_values, plan.environment_values());
                drop(resolved_secrets);

                let max_total = authorized_max_output as usize;
                let (capped_stdout, capped_stderr) =
                    if redacted_stdout.len() + redacted_stderr.len() > max_total {
                        truncated.store(true, Ordering::Release);
                        cap_redacted_streams(redacted_stdout, redacted_stderr, max_total)
                    } else {
                        (redacted_stdout, redacted_stderr)
                    };
                (
                    capped_stdout,
                    capped_stderr,
                    stdout_redactions + stderr_redactions,
                )
            } else {
                drop(resolved_secrets);
                (stdout, stderr, 0)
            };

        SandboxExecResult::new(
            exit_code,
            stdout,
            stderr,
            truncated.load(Ordering::Acquire),
            request.max_output_bytes(),
        )
        .map(|res| {
            res.with_redacted_secret_count(redacted_secret_count)
                .with_timed_out(timed_out)
                .with_interrupted(interrupted)
        })
    }

    async fn collect_successful_output_candidate(
        &self,
        _lease: &mut SandboxLease,
    ) -> std::result::Result<Option<BrokeredOutputCandidateEvidence>, SandboxRuntimeError> {
        Ok(None)
    }

    async fn activate_process_session(
        &self,
        _lease: &mut SandboxLease,
        _request: SandboxExecRequest,
    ) -> std::result::Result<ProcessSessionHandle, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::CapabilityMismatch,
        ))
    }

    async fn exchange(
        &self,
        _session: &ProcessSessionHandle,
        _request: BoundedStdioExchange,
    ) -> std::result::Result<BoundedStdioReply, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::CapabilityMismatch,
        ))
    }

    async fn terminate(
        &self,
        lease: &mut SandboxLease,
    ) -> std::result::Result<SandboxTermination, SandboxRuntimeError> {
        let pid_to_kill = {
            let mut guard = self.leases.lock().await;
            if let Some(entry) = guard.remove(lease.lease_id()) {
                entry.running_pid
            } else {
                None
            }
        };
        if let Some(pid) = pid_to_kill {
            let _ = tokio::task::spawn_blocking(move || terminate_process_group(pid)).await;
        }
        Ok(lease.mark_terminated())
    }

    async fn reconcile(
        &self,
        request: ReconcileRequest,
    ) -> std::result::Result<ReconcileOutcome, SandboxRuntimeError> {
        if request.backend() != self.config.backend {
            return Ok(ReconcileOutcome::IdentityMismatch);
        }
        let guard = self.leases.lock().await;
        match guard.get(request.lease_id()) {
            None => Ok(ReconcileOutcome::NotFound),
            Some(entry) if entry.terminated => Ok(ReconcileOutcome::Terminated),
            Some(entry) if entry.running_pid.is_some() => Ok(ReconcileOutcome::Running),
            Some(_) => Ok(ReconcileOutcome::Prepared),
        }
    }

    async fn reconcile_startup(
        &self,
        request: SandboxStartupReconcileRequest,
    ) -> std::result::Result<SandboxStartupReconcileReport, SandboxRuntimeError> {
        let mut outcomes = Vec::new();
        let mut guard = self.leases.lock().await;
        for entry in request.entries() {
            if let Some(claim) = entry.claim() {
                let disposition = if let Some(lease) = guard.remove(claim.lease_id()) {
                    if let Some(pid) = lease.running_pid {
                        let _ =
                            tokio::task::spawn_blocking(move || terminate_process_group(pid)).await;
                    }
                    StartupClaimDisposition::Terminated
                } else {
                    StartupClaimDisposition::NotFound
                };
                outcomes.push(StartupClaimOutcome::new(
                    claim.execution_id().clone(),
                    disposition,
                ));
            }
        }
        SandboxStartupReconcileReport::new(&request, outcomes, 0, 0, 0, 0)
    }

    async fn health(&self) -> BackendHealth {
        if self.shell_executable.is_file() {
            BackendHealth::Ready(self.attestation.clone())
        } else {
            BackendHealth::Unavailable(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ))
        }
    }
}

/// Fail-closed [`WorkspaceOutputApplyPort`] used when running with [`NativeLocalSandboxRuntime`]
/// (native local runs execute directly inside the authorized workspace and never produce
/// Docker brokered output candidates).
pub struct NativeLocalOutputBroker;

#[async_trait]
impl WorkspaceOutputApplyPort for NativeLocalOutputBroker {
    async fn preview(
        &self,
        _candidate: &BrokeredOutputCandidateEvidence,
    ) -> std::result::Result<BrokeredOutputPreview, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::CapabilityMismatch,
        ))
    }

    async fn prepare_apply_plan(
        &self,
        _candidate: &BrokeredOutputCandidateEvidence,
        _workspace_id: &str,
        _workspace_root: &Path,
    ) -> std::result::Result<BrokeredOutputApplyPlan, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::CapabilityMismatch,
        ))
    }

    async fn apply_once(
        &self,
        _request: WorkspaceOutputApplyRuntimeRequest,
    ) -> std::result::Result<WorkspaceOutputApplyResult, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::CapabilityMismatch,
        ))
    }

    async fn discard(
        &self,
        _candidate: &BrokeredOutputCandidateEvidence,
    ) -> std::result::Result<(), SandboxRuntimeError> {
        Ok(())
    }

    async fn reconcile_startup(
        &self,
        _request: BrokeredOutputStartupReconcileRequest,
    ) -> std::result::Result<BrokeredOutputStartupReconcileReport, SandboxRuntimeError> {
        BrokeredOutputStartupReconcileReport::new(0, 0, 0, 0)
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::ReconcileFailed))
    }
}

struct ScratchDir {
    path: PathBuf,
}

impl ScratchDir {
    fn create() -> std::io::Result<Self> {
        let path =
            std::env::temp_dir().join(format!("zen-native-scratch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    use zen_agent_domain::{
        ApprovalMode, ApprovalScope, EnvironmentPolicy, ExecutionIdentity, ExecutionMode,
        ExecutionOrigin, LeaseNonce, LeaseOwnerToken, MountAccess, MountRule, NetworkMode,
        ProcessPolicy, ProgramOutputStream, ResourceLimits, RiskAssessment, RiskClass,
        SandboxExecutionPlanInput, SandboxRequestIdentity, SecurityDigest, SHELL_DEFAULT_TIMEOUT_SECS,
        SHELL_MAX_TIMEOUT_SECS,
    };

    const TEST_PLAINTEXT_SECRET: &str = "sk-test-secret-123456";

    fn test_digest(text: &str) -> SecurityDigest {
        let mut hasher = Sha256::new();
        hasher.update(text.as_bytes());
        SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).unwrap()
    }

    fn shell_runtime(
        timeout: Duration,
        hub: Arc<ProgramExecutionObserverHub>,
    ) -> NativeLocalSandboxRuntime {
        NativeLocalSandboxRuntime::new(
            NativeLocalSandboxConfig {
                backend: current_host_native_backend(),
                timeout,
                max_input_bytes: 1_048_576,
                max_output_bytes: 1_048_576,
            },
            BackendGeneration::new(1).unwrap(),
        )
        .unwrap()
        .with_program_observer_hub(hub)
    }

    fn native_prepare_request() -> SandboxPrepareRequest {
        SandboxPrepareRequest::new(
            SandboxLeaseId::new(),
            LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
            LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap(),
        )
    }

    fn build_shell_plan(
        runtime: &NativeLocalSandboxRuntime,
        workspace: &Path,
        command: &str,
        operation: ProcessOperationKind,
        timeout_secs: u64,
        max_output_bytes: u64,
    ) -> (SandboxExecutionPlan, SandboxExecRequest) {
        let backend = runtime.backend();
        let attestation = runtime.attestation();
        let auth_canon = std::fs::canonicalize(workspace).unwrap();
        let shell_canon = std::fs::canonicalize(default_native_shell_executable()).unwrap();
        let auth_display = normalize_native_display_path(&auth_canon);
        let auth_binding = ResourceBinding::new(
            auth_display.clone(),
            inspect_native_resource_identity(&auth_canon, backend).unwrap(),
        )
        .unwrap();
        let work_binding = auth_binding.clone();
        let exec_display = normalize_native_display_path(&shell_canon);
        let exec_binding = ResourceBinding::new(
            exec_display.clone(),
            inspect_native_resource_identity(&shell_canon, backend).unwrap(),
        )
        .unwrap();
        let flag = if cfg!(windows) { "/C" } else { "-c" };
        let argv = vec![exec_display, flag.to_owned(), command.to_owned()];
        let resources = ResourceLimits::bounded_defaults()
            .with_output_limit(max_output_bytes)
            .unwrap()
            .with_timeout_seconds(timeout_secs)
            .unwrap();
        let exec =
            SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes()).unwrap();
        let request_identity =
            SandboxRequestIdentity::from_normalized(&argv, test_digest(""), 0).unwrap();
        let (risk_classes, mount_access, allow_children) = match operation {
            ProcessOperationKind::ShellReadOnly => (
                [RiskClass::Read, RiskClass::ProcessExecute],
                MountAccess::ReadOnly,
                false,
            ),
            _ => (
                [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
                MountAccess::ReadWrite,
                true,
            ),
        };
        let plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
            execution_id: ExecutionIdentity::new(),
            schema_revision: 1,
            policy_revision: "v0.20.0-opaque-shell-once-v1".to_owned(),
            workspace_id: "ws-personal-test".to_owned(),
            session_id: "550e8400-e29b-41d4-a716-446655440099".to_owned(),
            task_id: "550e8400-e29b-41d4-a716-446655440100".to_owned(),
            origin: ExecutionOrigin::LocalInteractive,
            tool_name: "native.shell.run".to_owned(),
            tool_descriptor_digest: test_digest("native.shell.run"),
            backend,
            backend_version: attestation.backend_version().to_owned(),
            backend_attestation_digest: attestation.attestation_digest().clone(),
            authorization_root: auth_binding.clone(),
            working_directory: work_binding,
            executable: exec_binding,
            inputs: Vec::new(),
            request_identity,
            mounts: vec![MountRule::new(
                auth_binding,
                "/workspace",
                mount_access,
                Some(resources.scratch_bytes()),
                Some(10_000),
            )
            .unwrap()],
            network: NetworkMode::None,
            environment: EnvironmentPolicy::empty(),
            environment_values: BTreeMap::new(),
            resources,
            process: ProcessPolicy {
                operation,
                mode: ExecutionMode::OneShot,
                allow_children,
                kill_process_tree: true,
            },
            process_session_ttl_seconds: None,
            normalized_action_digest: test_digest(command),
            risk: RiskAssessment::new(risk_classes, ["sandbox.opaque_shell"]).unwrap(),
            approval_mode: ApprovalMode::ApproveOnce,
            legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
            required_controls: attestation.supported_controls().clone(),
        })
        .unwrap();
        (plan, exec)
    }

    fn shell_dump_files_command() -> &'static str {
        if cfg!(windows) {
            "type stdout.bin & type stderr.bin 1>&2"
        } else {
            "cat stdout.bin; cat stderr.bin 1>&2"
        }
    }

    fn line_of_len(prefix: &str, filler: u8, len: usize) -> Vec<u8> {
        let mut line = prefix.as_bytes().to_vec();
        while line.len() < len {
            line.push(filler);
        }
        line
    }

    #[tokio::test]
    async fn opaque_shell_streams_redacted_stdout_and_stderr_progress_events() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let stdout_payload = format!(
            "out line {TEST_PLAINTEXT_SECRET}\n\
             SPIN 10%\rSPIN 100%\n\
             https://bucket.oss-cn-beijing.aliyuncs.com/shot.mp4?OSSAccessKeyId=LTAI5tFakeKey123&Expires=1799999999&Signature=abc%2Fdef%3D&security-token=CAISfakeToken\n"
        );
        let stderr_payload = format!(
            "err line {TEST_PLAINTEXT_SECRET}\n\
             https://alice:hunter2@media.internal/clip.mp4\n"
        );
        std::fs::write(workspace.join("stdout.bin"), stdout_payload.as_bytes()).unwrap();
        std::fs::write(workspace.join("stderr.bin"), stderr_payload.as_bytes()).unwrap();

        let hub = Arc::new(ProgramExecutionObserverHub::new());
        let runtime = shell_runtime(Duration::from_secs(30), hub.clone());
        let (plan, exec) = build_shell_plan(
            &runtime,
            &workspace,
            shell_dump_files_command(),
            ProcessOperationKind::OpaqueShell,
            30,
            1_048_576,
        );
        let execution_id = plan.execution_id().to_string();
        let (progress_tx, mut progress_rx) = mpsc::channel(32);
        let _observer_guard =
            hub.register(execution_id.clone(), CancellationToken::new(), progress_tx);

        let mut lease = runtime
            .prepare(plan, native_prepare_request())
            .await
            .expect("prepare opaque shell");
        let result = runtime
            .activate_one_shot(&mut lease, exec)
            .await
            .expect("activate opaque shell");
        assert_eq!(result.exit_code(), 0);
        assert_eq!(
            result.stdout(),
            stdout_payload.as_bytes(),
            "captured stdout must stay lossless"
        );
        assert_eq!(
            result.stderr(),
            stderr_payload.as_bytes(),
            "captured stderr must stay lossless"
        );

        let mut events = Vec::new();
        while let Ok(event) = progress_rx.try_recv() {
            events.push(event);
        }
        assert_eq!(
            events.len(),
            6,
            "expected every stdout/stderr line as a progress event, got {:?}",
            events
                .iter()
                .map(|event| (event.stream(), event.line_redacted()))
                .collect::<Vec<_>>()
        );
        assert!(
            events
                .iter()
                .any(|event| event.stream() == ProgramOutputStream::Stdout),
            "missing stdout progress events"
        );
        assert!(
            events
                .iter()
                .any(|event| event.stream() == ProgramOutputStream::Stderr),
            "missing stderr progress events"
        );
        let stdout_lines: Vec<&str> = events
            .iter()
            .filter(|event| event.stream() == ProgramOutputStream::Stdout)
            .map(ProgramProgressEvent::line_redacted)
            .collect();
        assert!(
            stdout_lines.contains(&"SPIN 10%"),
            "`\\r` progress bar was not split into progress lines: {stdout_lines:?}"
        );
        assert!(
            stdout_lines.contains(&"SPIN 100%"),
            "`\\r` progress bar was not split into progress lines: {stdout_lines:?}"
        );
        for event in &events {
            assert_eq!(event.execution_id(), execution_id);
            let line = event.line_redacted();
            assert!(
                line.len() <= PROGRESS_LINE_MAX_BYTES,
                "progress line exceeded {PROGRESS_LINE_MAX_BYTES} bytes: {}",
                line.len()
            );
            assert!(
                !line.chars().any(char::is_control),
                "control character leaked into progress: {line:?}"
            );
            for needle in [
                TEST_PLAINTEXT_SECRET,
                "LTAI5tFakeKey123",
                "abc%2Fdef%3D",
                "CAISfakeToken",
                "hunter2",
                "alice:",
            ] {
                assert!(
                    !line.contains(needle),
                    "plaintext credential {needle} leaked into progress: {line}"
                );
            }
        }
        assert!(
            events
                .iter()
                .any(|event| event.line_redacted().contains("[REDACTED]")),
            "no redacted progress line observed"
        );
        assert!(
            events.iter().any(|event| {
                event
                    .line_redacted()
                    .contains("https://[REDACTED]@media.internal/clip.mp4")
            }),
            "URL userinfo was not redacted: {:?}",
            events
                .iter()
                .map(ProgramProgressEvent::line_redacted)
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn shell_dual_stream_progress_shares_rate_limiter_and_caps_line_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let join_lines = |lines: &[Vec<u8>]| {
            let mut bytes = Vec::new();
            for line in lines {
                bytes.extend_from_slice(line);
                bytes.push(b'\n');
            }
            bytes
        };
        let stdout_payload = join_lines(
            &(0..200)
                .map(|index| line_of_len(&format!("OUT-{index:03}-"), b'o', 1024))
                .collect::<Vec<_>>(),
        );
        let stderr_payload = join_lines(
            &(0..200)
                .map(|index| line_of_len(&format!("ERR-{index:03}-"), b'e', 1024))
                .collect::<Vec<_>>(),
        );
        std::fs::write(workspace.join("stdout.bin"), &stdout_payload).unwrap();
        std::fs::write(workspace.join("stderr.bin"), &stderr_payload).unwrap();

        let hub = Arc::new(ProgramExecutionObserverHub::new());
        let runtime = shell_runtime(Duration::from_secs(30), hub.clone());
        let (plan, exec) = build_shell_plan(
            &runtime,
            &workspace,
            shell_dump_files_command(),
            ProcessOperationKind::OpaqueShell,
            30,
            2 * 1024 * 1024,
        );
        let execution_id = plan.execution_id().to_string();
        let (progress_tx, mut progress_rx) = mpsc::channel(4096);
        let _observer_guard =
            hub.register(execution_id, CancellationToken::new(), progress_tx);

        let mut lease = runtime
            .prepare(plan, native_prepare_request())
            .await
            .expect("prepare opaque shell");
        let result = runtime
            .activate_one_shot(&mut lease, exec)
            .await
            .expect("activate opaque shell");
        assert_eq!(result.exit_code(), 0);
        assert!(!result.truncated(), "dual-stream capture must not truncate");
        assert_eq!(
            result.stdout(),
            stdout_payload.as_slice(),
            "captured stdout must stay lossless"
        );
        assert_eq!(
            result.stderr(),
            stderr_payload.as_slice(),
            "captured stderr must stay lossless"
        );

        let mut events = Vec::new();
        while let Ok(event) = progress_rx.try_recv() {
            events.push(event);
        }
        assert!(
            events.len() >= 8,
            "expected the shared initial burst of 8 progress events, got {}",
            events.len()
        );
        assert!(
            events.len() < 400,
            "dual-stream progress was not rate limited: {} events",
            events.len()
        );
        let max_elapsed_ms = events
            .iter()
            .map(ProgramProgressEvent::elapsed_ms)
            .max()
            .unwrap_or(0);
        let shared_token_bucket_ceiling = 8 + max_elapsed_ms / 100 + 1;
        assert!(
            events.len() as u64 <= shared_token_bucket_ceiling,
            "dual-stream progress exceeded the shared 8/100ms token bucket: {} events within {}ms",
            events.len(),
            max_elapsed_ms
        );
        for event in &events {
            let line = event.line_redacted();
            assert!(
                line.len() <= PROGRESS_LINE_MAX_BYTES,
                "progress line exceeded {PROGRESS_LINE_MAX_BYTES} bytes: {}",
                line.len()
            );
            assert!(
                !line.chars().any(char::is_control),
                "control character leaked into progress: {line:?}"
            );
        }

        // Deterministic 4 KiB staging cap check: a delimiter-less line larger than the cap
        // still yields a bounded progress line without disturbing the captured output.
        let shell_line_config =
            ProgressLineConfig::for_operation(ProcessOperationKind::OpaqueShell);
        let mut splitter = ProgressLineSplitter::new(shell_line_config);
        let mut staged = Vec::new();
        splitter.push(&vec![b'x'; 10 * 1024], |line, _| staged.push(line.to_vec()));
        assert!(staged.is_empty(), "delimiter-less bytes must stay staged");
        assert_eq!(
            splitter.buffered_len(),
            PROGRESS_LINE_STAGING_MAX_BYTES,
            "staging buffer must be capped at 4 KiB"
        );
        assert_eq!(PROGRESS_LINE_STAGING_MAX_BYTES, 4 * 1024);
        splitter.push(b"\n", |line, _| staged.push(line.to_vec()));
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].len(), 4 * 1024);

        // Truncation-boundary URL userinfo cleanup: a line cut mid-authority before
        // the `@` must not leak its `user:pass` tail.
        let boundary_line = format!("{}https://alice:hunter2", "x".repeat(495));
        let truncated_boundary = truncate_progress_line(&boundary_line, false);
        assert!(truncated_boundary.len() <= PROGRESS_LINE_MAX_BYTES);
        assert!(
            !truncated_boundary.contains("alice") && !truncated_boundary.contains("hunter2"),
            "truncation boundary leaked URL userinfo: {truncated_boundary}"
        );
        // Issue 3: the boundary cleanup is only for lines that were actually
        // truncated. A complete in-budget line mirrors
        // `shell_output_offload::redact_shell_stream(text, truncated=false)` and is
        // left untouched (the complete-URL rule needs an `@`).
        let complete_in_budget = "https://alice:hunter2";
        assert!(complete_in_budget.len() <= PROGRESS_LINE_MAX_BYTES);
        assert_eq!(
            truncate_progress_line(complete_in_budget, false),
            complete_in_budget,
            "complete in-budget lines must not get truncated-boundary cleanup"
        );

        let mut payload = vec![b'y'; 10 * 1024];
        payload.push(b'\n');
        let (progress_tx, mut progress_rx) = mpsc::channel(8);
        let _guard = hub.register("exec-staging-cap", CancellationToken::new(), progress_tx);
        let observer = hub.observer("exec-staging-cap").unwrap();
        let context = StreamProgressContext::new(
            "exec-staging-cap".to_owned(),
            ProgramOutputStream::Stdout,
            observer,
            Arc::new(Vec::new()),
            BTreeMap::new(),
            Instant::now(),
            Arc::new(std::sync::Mutex::new(ProgressRateLimiter::new(
                Instant::now(),
                SHELL_PROGRESS_BURST_LINES,
                SHELL_PROGRESS_REFILL_INTERVAL,
            ))),
        );
        let budget = Arc::new(AtomicUsize::new(payload.len()));
        let truncated = Arc::new(AtomicBool::new(false));
        let mut reader: &[u8] = &payload;
        let captured = read_bounded_stream_with_progress(
            &mut reader,
            budget,
            truncated,
            context,
            shell_line_config,
        )
        .await;
        assert_eq!(
            captured, payload,
            "progress staging must not affect captured output"
        );
        let event = progress_rx
            .try_recv()
            .expect("long line must still emit one progress event");
        assert_eq!(event.stream(), ProgramOutputStream::Stdout);
        assert!(
            event.line_redacted().len() <= PROGRESS_LINE_MAX_BYTES,
            "long line progress event exceeded {PROGRESS_LINE_MAX_BYTES} bytes"
        );
    }

    #[test]
    fn opaque_shell_honors_strict_lower_operator_timeout_and_allows_600s_when_default() {
        assert_eq!(SHELL_DEFAULT_TIMEOUT_SECS, 120);
        assert_eq!(SHELL_MAX_TIMEOUT_SECS, 600);
        // A strict operator timeout below the historical 120s default is never widened.
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::OpaqueShell,
                300_000,
                Duration::from_secs(30)
            ),
            Duration::from_secs(30)
        );
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::OpaqueShell,
                10_000,
                Duration::from_secs(30)
            ),
            Duration::from_secs(10)
        );
        // The default (>= 120s) operator timeout lets OpaqueShell plans float up to 600s.
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::OpaqueShell,
                300_000,
                Duration::from_secs(120)
            ),
            Duration::from_secs(300)
        );
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::OpaqueShell,
                600_000,
                Duration::from_secs(120)
            ),
            Duration::from_secs(600)
        );
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::OpaqueShell,
                900_000,
                Duration::from_secs(120)
            ),
            Duration::from_secs(600)
        );
        // ShellReadOnly stays capped at 120s even when plan or config ask for more.
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::ShellReadOnly,
                300_000,
                Duration::from_secs(120)
            ),
            Duration::from_secs(120)
        );
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::ShellReadOnly,
                300_000,
                Duration::from_secs(300)
            ),
            Duration::from_secs(120)
        );
        // A strict lower operator timeout still constrains ShellReadOnly and FixedProgram.
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::ShellReadOnly,
                120_000,
                Duration::from_secs(30)
            ),
            Duration::from_secs(30)
        );
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::FixedProgram,
                300_000,
                Duration::from_secs(120)
            ),
            Duration::from_secs(120)
        );
        // Wall clock keeps its 1s floor.
        assert_eq!(
            effective_wall_clock(
                ProcessOperationKind::OpaqueShell,
                10,
                Duration::from_secs(30)
            ),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn fixed_program_progress_keeps_newline_only_uncapped_staging_and_long_secret_redaction() {
        let fixed_config = ProgressLineConfig::for_operation(ProcessOperationKind::FixedProgram);
        assert!(!fixed_config.split_on_carriage_return);
        assert_eq!(fixed_config.max_line_bytes, None);

        // FixedProgram keeps its historical `\n`-only framing: a bare `\r` is not a delimiter.
        let mut splitter = ProgressLineSplitter::new(fixed_config);
        let mut staged: Vec<Vec<u8>> = Vec::new();
        splitter.push(b"carriage\rreturn\nnext-line\n", |line, _| {
            staged.push(line.to_vec())
        });
        assert_eq!(
            staged,
            vec![b"carriage\rreturn".to_vec(), b"next-line".to_vec()]
        );
        staged.clear();

        // ... and uncapped staging so a long literal secret crossing the 4 KiB
        // staging cap is still presented whole to `redact_sensitive_bytes`.
        let long_secret = format!("LONGSECRET{}", "s".repeat(5_000));
        assert!(long_secret.len() > PROGRESS_LINE_STAGING_MAX_BYTES);
        let mut payload = b"PREFIX ".to_vec();
        payload.extend_from_slice(long_secret.as_bytes());
        payload.extend_from_slice(b" suffix\n");
        splitter.push(&payload, |line, _| staged.push(line.to_vec()));
        assert_eq!(staged.len(), 1);
        assert_eq!(
            staged[0].len(),
            payload.len() - 1,
            "FixedProgram staging must not be capped at 4 KiB"
        );
        let redacted = redact_progress_line(&staged[0], &[long_secret.as_str()], &BTreeMap::new());
        assert!(
            redacted.starts_with("PREFIX [REDACTED] suffix"),
            "{redacted}"
        );
        assert!(!redacted.contains("LONGSECRET"));
        let event_line = truncate_progress_line(&redacted, false);
        assert!(event_line.len() <= PROGRESS_LINE_MAX_BYTES);
        assert!(event_line.starts_with("PREFIX [REDACTED]"));

        // Shells still split on `\r` and cap staging at 4 KiB.
        let shell_config =
            ProgressLineConfig::for_operation(ProcessOperationKind::ShellReadOnly);
        assert!(shell_config.split_on_carriage_return);
        assert_eq!(
            shell_config.max_line_bytes,
            Some(PROGRESS_LINE_STAGING_MAX_BYTES)
        );
        let mut shell_splitter = ProgressLineSplitter::new(shell_config);
        let mut shell_lines: Vec<Vec<u8>> = Vec::new();
        shell_splitter.push(b"SPIN 10%\rSPIN 100%\n", |line, _| {
            shell_lines.push(line.to_vec())
        });
        assert_eq!(
            shell_lines,
            vec![b"SPIN 10%".to_vec(), b"SPIN 100%".to_vec()]
        );
    }

    #[test]
    fn progress_blank_lines_do_not_consume_rate_limiter_tokens() {
        let hub = ProgramExecutionObserverHub::new();
        let (progress_tx, mut progress_rx) = mpsc::channel(64);
        let _guard = hub.register("exec-blank", CancellationToken::new(), progress_tx);
        let observer = hub.observer("exec-blank").unwrap();
        let mut context = StreamProgressContext::new(
            "exec-blank".to_owned(),
            ProgramOutputStream::Stdout,
            observer,
            Arc::new(Vec::new()),
            BTreeMap::new(),
            Instant::now(),
            // No refill: exactly the initial burst of 8 tokens is available.
            Arc::new(std::sync::Mutex::new(ProgressRateLimiter::new(
                Instant::now(),
                SHELL_PROGRESS_BURST_LINES,
                Duration::from_secs(3_600),
            ))),
        );
        for _ in 0..100 {
            context.emit_line(b"   ", false);
            context.emit_line(b"\x07\x08", false);
            context.emit_line(b"\t ", false);
        }
        assert!(
            progress_rx.try_recv().is_err(),
            "blank lines must never emit progress"
        );
        for index in 0..8 {
            context.emit_line(format!("line-{index}").as_bytes(), false);
        }
        let mut emitted = Vec::new();
        while let Ok(event) = progress_rx.try_recv() {
            emitted.push(event.line_redacted().to_owned());
        }
        assert_eq!(
            emitted.len(),
            8,
            "blank lines consumed rate-limiter tokens: {emitted:?}"
        );
        context.emit_line(b"line-dropped", false);
        assert!(
            progress_rx.try_recv().is_err(),
            "the 9th non-blank line must be dropped once the burst is exhausted"
        );
    }

    #[tokio::test]
    async fn capture_budget_truncation_mid_url_userinfo_redacts_short_trailing_line() {
        let payload = b"fetch https://alice:hunter2@host/pkg\n";
        let hub = ProgramExecutionObserverHub::new();
        let (progress_tx, mut progress_rx) = mpsc::channel(8);
        let _guard = hub.register("exec-budget-userinfo", CancellationToken::new(), progress_tx);
        let observer = hub.observer("exec-budget-userinfo").unwrap();
        let context = StreamProgressContext::new(
            "exec-budget-userinfo".to_owned(),
            ProgramOutputStream::Stderr,
            observer,
            Arc::new(Vec::new()),
            BTreeMap::new(),
            Instant::now(),
            Arc::new(std::sync::Mutex::new(ProgressRateLimiter::new(
                Instant::now(),
                FIXED_PROGRAM_PROGRESS_BURST_LINES,
                FIXED_PROGRAM_PROGRESS_REFILL_INTERVAL,
            ))),
        );
        // Cut right inside `https://alice:hunter2` (before `@`).
        let budget = Arc::new(AtomicUsize::new(27));
        let truncated = Arc::new(AtomicBool::new(false));
        let mut reader: &[u8] = payload;
        let captured = read_bounded_stream_with_progress(
            &mut reader,
            budget,
            truncated.clone(),
            context,
            ProgressLineConfig::for_operation(ProcessOperationKind::FixedProgram),
        )
        .await;
        assert_eq!(captured.len(), 27);
        assert!(truncated.load(Ordering::SeqCst));
        let mut lines = Vec::new();
        while let Ok(event) = progress_rx.try_recv() {
            lines.push(event.line_redacted().to_owned());
        }
        assert_eq!(lines.len(), 1, "expected trailing partial line: {lines:?}");
        assert!(
            lines[0].contains("https://[REDACTED]"),
            "expected redacted URL userinfo, got: {:?}",
            lines[0]
        );
        assert!(
            !lines[0].contains("hunter2"),
            "plaintext password leaked at capture-budget boundary: {:?}",
            lines[0]
        );
    }

    #[tokio::test]
    async fn staging_cap_truncation_with_post_redaction_shrink_redacts_url_userinfo() {
        // 4075 control bytes + "https://alice:hunter2" == 4096 bytes (cut before `@`).
        // After stripping control bytes, the line shrinks well below 512 bytes.
        let mut payload = vec![0x07u8; 4075];
        payload.extend_from_slice(b"https://alice:hunter2@host/pkg\n");
        let hub = ProgramExecutionObserverHub::new();
        let (progress_tx, mut progress_rx) = mpsc::channel(8);
        let _guard = hub.register("exec-stage-userinfo", CancellationToken::new(), progress_tx);
        let observer = hub.observer("exec-stage-userinfo").unwrap();
        let context = StreamProgressContext::new(
            "exec-stage-userinfo".to_owned(),
            ProgramOutputStream::Stdout,
            observer,
            Arc::new(Vec::new()),
            BTreeMap::new(),
            Instant::now(),
            Arc::new(std::sync::Mutex::new(ProgressRateLimiter::new(
                Instant::now(),
                SHELL_PROGRESS_BURST_LINES,
                SHELL_PROGRESS_REFILL_INTERVAL,
            ))),
        );
        let budget = Arc::new(AtomicUsize::new(payload.len()));
        let truncated = Arc::new(AtomicBool::new(false));
        let mut reader: &[u8] = &payload;
        let _ = read_bounded_stream_with_progress(
            &mut reader,
            budget,
            truncated,
            context,
            ProgressLineConfig::for_operation(ProcessOperationKind::OpaqueShell),
        )
        .await;
        let event = progress_rx
            .try_recv()
            .expect("expected redacted progress line");
        assert!(
            event.line_redacted().contains("https://[REDACTED]"),
            "expected redacted URL userinfo, got: {:?}",
            event.line_redacted()
        );
        assert!(
            !event.line_redacted().contains("hunter2"),
            "plaintext password leaked after staging-cap shrink: {:?}",
            event.line_redacted()
        );
    }

    #[tokio::test]
    async fn shell_progress_continues_emitting_past_capture_budget_while_out_stays_bounded() {
        let payload = format!(
            "{}\n{}\n{}\n",
            "first-line-".to_owned() + &"a".repeat(30),
            "second-line-".to_owned() + &"b".repeat(40),
            "third-line-after-budget-".to_owned() + &"c".repeat(40),
        );
        let hub = ProgramExecutionObserverHub::new();
        let (progress_tx, mut progress_rx) = mpsc::channel(16);
        let _guard = hub.register("exec-past-budget", CancellationToken::new(), progress_tx);
        let observer = hub.observer("exec-past-budget").unwrap();
        let context = StreamProgressContext::new(
            "exec-past-budget".to_owned(),
            ProgramOutputStream::Stdout,
            observer,
            Arc::new(Vec::new()),
            BTreeMap::new(),
            Instant::now(),
            Arc::new(std::sync::Mutex::new(ProgressRateLimiter::new(
                Instant::now(),
                SHELL_PROGRESS_BURST_LINES,
                SHELL_PROGRESS_REFILL_INTERVAL,
            ))),
        );
        let budget = Arc::new(AtomicUsize::new(64));
        let truncated = Arc::new(AtomicBool::new(false));
        let mut reader: &[u8] = payload.as_bytes();
        let captured = read_bounded_stream_with_progress(
            &mut reader,
            budget,
            truncated.clone(),
            context,
            ProgressLineConfig::for_operation(ProcessOperationKind::OpaqueShell),
        )
        .await;
        assert_eq!(captured.len(), 64);
        assert!(truncated.load(Ordering::SeqCst));
        let mut lines = Vec::new();
        while let Ok(event) = progress_rx.try_recv() {
            lines.push(event.line_redacted().to_owned());
        }
        assert!(
            lines.iter().any(|line| line.starts_with("third-line-after-budget-")),
            "expected shell progress past 64-byte capture budget, got: {lines:?}"
        );
    }
}
