use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
#[cfg(feature = "init-runtime")]
use std::process::Stdio;

#[cfg(feature = "init-runtime")]
use crate::{read_frame, write_frame, ActivationMode, Frame, ProtocolLimits};
use serde::Deserialize;
use sha2::{Digest, Sha256};
#[cfg(feature = "init-runtime")]
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
#[cfg(feature = "init-runtime")]
use tokio::process::Command;
#[cfg(feature = "init-runtime")]
use tokio::time::{Duration, Instant};

const BUNDLE_MANIFEST_MAX_BYTES: usize = 64 * 1024;
#[cfg(feature = "init-runtime")]
const OUTPUT_EXPORT_BARRIER_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(feature = "init-runtime")]
const WORKLOAD_QUIESCE_TIMEOUT: Duration = Duration::from_secs(3);
#[cfg(all(unix, feature = "init-runtime"))]
const WORKLOAD_TERM_GRACE: Duration = Duration::from_millis(200);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkloadBundleManifest {
    pub schema_revision: String,
    pub platform: String,
    pub entry: String,
    pub entry_sha256: String,
    pub interpreter: Option<BundleFile>,
    pub dependencies: Vec<BundleFile>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleFile {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug)]
pub enum InitError {
    Protocol,
    Bundle,
    Spawn,
    Io,
    OutputLimit,
}

impl WorkloadBundleManifest {
    pub fn load_and_verify(bundle_root: &Path) -> Result<Self, InitError> {
        let bytes =
            std::fs::read(bundle_root.join("manifest.json")).map_err(|_| InitError::Bundle)?;
        if bytes.len() > BUNDLE_MANIFEST_MAX_BYTES {
            return Err(InitError::Bundle);
        }
        let manifest: Self = serde_json::from_slice(&bytes).map_err(|_| InitError::Bundle)?;
        if manifest.schema_revision != "v0.20.0-workload-bundle-v1"
            || manifest.platform != "linux"
            || manifest.dependencies.len() > 128
        {
            return Err(InitError::Bundle);
        }
        let mut paths = BTreeSet::new();
        verify_file(bundle_root, &manifest.entry, &manifest.entry_sha256)?;
        paths.insert(manifest.entry.clone());
        if let Some(interpreter) = &manifest.interpreter {
            verify_file(bundle_root, &interpreter.path, &interpreter.sha256)?;
            if !paths.insert(interpreter.path.clone()) {
                return Err(InitError::Bundle);
            }
        }
        for dependency in &manifest.dependencies {
            verify_file(bundle_root, &dependency.path, &dependency.sha256)?;
            if !paths.insert(dependency.path.clone()) {
                return Err(InitError::Bundle);
            }
        }
        Ok(manifest)
    }

    pub fn load_and_verify_linux_abi(
        bundle_root: &Path,
        image_platform: &str,
    ) -> Result<Self, InitError> {
        let manifest = Self::load_and_verify(bundle_root)?;
        let expected_machine = linux_machine_for_platform(image_platform)?;
        if !manifest.dependencies.is_empty() {
            return Err(InitError::Bundle);
        }
        let entry = std::fs::read(checked_bundle_path(bundle_root, &manifest.entry)?)
            .map_err(|_| InitError::Bundle)?;
        match &manifest.interpreter {
            None => {
                if inspect_linux_elf(&entry, expected_machine)?.is_some() {
                    return Err(InitError::Bundle);
                }
            }
            Some(interpreter) => {
                let logical_interpreter =
                    format!("/.zen-bundle/{}", interpreter.path.replace('\\', "/"));
                if entry.starts_with(b"\x7fELF") {
                    return Err(InitError::Bundle);
                }
                verify_bundle_script(&entry, &logical_interpreter)?;
                let interpreter_bytes =
                    std::fs::read(checked_bundle_path(bundle_root, &interpreter.path)?)
                        .map_err(|_| InitError::Bundle)?;
                if inspect_linux_elf(&interpreter_bytes, expected_machine)?.is_some() {
                    return Err(InitError::Bundle);
                }
            }
        }
        Ok(manifest)
    }

    #[cfg(feature = "init-runtime")]
    fn command(&self, bundle_root: &Path, argv: &[String]) -> Result<Command, InitError> {
        let logical_entry = format!("/.zen-bundle/{}", self.entry.replace('\\', "/"));
        if argv.first().map(String::as_str) != Some(logical_entry.as_str()) {
            return Err(InitError::Protocol);
        }
        let entry = checked_bundle_path(bundle_root, &self.entry)?;
        let mut command = if let Some(interpreter) = &self.interpreter {
            let mut command = Command::new(checked_bundle_path(bundle_root, &interpreter.path)?);
            command.arg(entry);
            command
        } else {
            Command::new(entry)
        };
        command.args(&argv[1..]);
        Ok(command)
    }
}

fn linux_machine_for_platform(image_platform: &str) -> Result<u16, InitError> {
    match image_platform {
        "linux/amd64" => Ok(62),
        "linux/arm64" => Ok(183),
        _ => Err(InitError::Bundle),
    }
}

fn inspect_linux_elf(bytes: &[u8], expected_machine: u16) -> Result<Option<String>, InitError> {
    if bytes.len() < 64
        || &bytes[..4] != b"\x7fELF"
        || bytes[4] != 2
        || bytes[5] != 1
        || bytes[6] != 1
        || !matches!(bytes[7], 0 | 3)
        || !matches!(u16::from_le_bytes([bytes[16], bytes[17]]), 2 | 3)
        || u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) != 1
        || u16::from_le_bytes([bytes[52], bytes[53]]) < 64
    {
        return Err(InitError::Bundle);
    }
    if u16::from_le_bytes([bytes[18], bytes[19]]) != expected_machine {
        return Err(InitError::Bundle);
    }
    let program_offset = usize::try_from(u64::from_le_bytes(
        bytes[32..40].try_into().map_err(|_| InitError::Bundle)?,
    ))
    .map_err(|_| InitError::Bundle)?;
    let program_entry_bytes = usize::from(u16::from_le_bytes([bytes[54], bytes[55]]));
    let program_entries = usize::from(u16::from_le_bytes([bytes[56], bytes[57]]));
    if program_entries == 0 || program_entry_bytes < 56 {
        return Err(InitError::Bundle);
    }
    let program_bytes = program_entry_bytes
        .checked_mul(program_entries)
        .and_then(|size| program_offset.checked_add(size))
        .filter(|end| *end <= bytes.len())
        .ok_or(InitError::Bundle)?;
    let mut interpreter = None;
    let mut dynamic_segment = None;
    let mut has_loadable_segment = false;
    for offset in (program_offset..program_bytes).step_by(program_entry_bytes) {
        let program_type = u32::from_le_bytes(
            bytes[offset..offset + 4]
                .try_into()
                .map_err(|_| InitError::Bundle)?,
        );
        if program_type == 1 {
            let value_offset = usize::try_from(u64::from_le_bytes(
                bytes[offset + 8..offset + 16]
                    .try_into()
                    .map_err(|_| InitError::Bundle)?,
            ))
            .map_err(|_| InitError::Bundle)?;
            let file_bytes = usize::try_from(u64::from_le_bytes(
                bytes[offset + 32..offset + 40]
                    .try_into()
                    .map_err(|_| InitError::Bundle)?,
            ))
            .map_err(|_| InitError::Bundle)?;
            let memory_bytes = u64::from_le_bytes(
                bytes[offset + 40..offset + 48]
                    .try_into()
                    .map_err(|_| InitError::Bundle)?,
            );
            if u64::try_from(file_bytes).map_err(|_| InitError::Bundle)? > memory_bytes
                || value_offset
                    .checked_add(file_bytes)
                    .filter(|end| *end <= bytes.len())
                    .is_none()
            {
                return Err(InitError::Bundle);
            }
            has_loadable_segment = true;
            continue;
        }
        if program_type == 2 {
            if dynamic_segment.is_some() {
                return Err(InitError::Bundle);
            }
            let value_offset = usize::try_from(u64::from_le_bytes(
                bytes[offset + 8..offset + 16]
                    .try_into()
                    .map_err(|_| InitError::Bundle)?,
            ))
            .map_err(|_| InitError::Bundle)?;
            let value_bytes = usize::try_from(u64::from_le_bytes(
                bytes[offset + 32..offset + 40]
                    .try_into()
                    .map_err(|_| InitError::Bundle)?,
            ))
            .map_err(|_| InitError::Bundle)?;
            value_offset
                .checked_add(value_bytes)
                .filter(|end| *end <= bytes.len())
                .ok_or(InitError::Bundle)?;
            dynamic_segment = Some((value_offset, value_bytes));
            continue;
        }
        if program_type != 3 {
            continue;
        }
        if interpreter.is_some() {
            return Err(InitError::Bundle);
        }
        let value_offset = usize::try_from(u64::from_le_bytes(
            bytes[offset + 8..offset + 16]
                .try_into()
                .map_err(|_| InitError::Bundle)?,
        ))
        .map_err(|_| InitError::Bundle)?;
        let value_bytes = usize::try_from(u64::from_le_bytes(
            bytes[offset + 32..offset + 40]
                .try_into()
                .map_err(|_| InitError::Bundle)?,
        ))
        .map_err(|_| InitError::Bundle)?;
        let end = value_offset
            .checked_add(value_bytes)
            .filter(|end| *end <= bytes.len())
            .ok_or(InitError::Bundle)?;
        let value = bytes[value_offset..end]
            .strip_suffix(&[0])
            .ok_or(InitError::Bundle)?;
        let value = std::str::from_utf8(value).map_err(|_| InitError::Bundle)?;
        if value.is_empty() || value.len() > 1024 || value.chars().any(char::is_control) {
            return Err(InitError::Bundle);
        }
        interpreter = Some(value.to_owned());
    }
    if !has_loadable_segment {
        return Err(InitError::Bundle);
    }
    if let Some((offset, size)) = dynamic_segment {
        verify_static_dynamic_segment(bytes, offset, size)?;
    }
    Ok(interpreter)
}

fn verify_static_dynamic_segment(
    bytes: &[u8],
    offset: usize,
    size: usize,
) -> Result<(), InitError> {
    const DT_NEEDED: i64 = 1;
    const DT_RPATH: i64 = 15;
    const DT_RUNPATH: i64 = 29;
    const DT_DEPAUDIT: i64 = 0x6fff_fefb;
    const DT_AUDIT: i64 = 0x6fff_fefc;
    const DT_AUXILIARY: i64 = 0x7fff_fffd;
    const DT_FILTER: i64 = 0x7fff_ffff;
    if size == 0 || !size.is_multiple_of(16) {
        return Err(InitError::Bundle);
    }
    let end = offset.checked_add(size).ok_or(InitError::Bundle)?;
    let dynamic = bytes.get(offset..end).ok_or(InitError::Bundle)?;
    let mut terminated = false;
    for entry in dynamic.chunks_exact(16) {
        let tag = i64::from_le_bytes(entry[..8].try_into().map_err(|_| InitError::Bundle)?);
        if tag == 0 {
            terminated = true;
            break;
        }
        if matches!(
            tag,
            DT_NEEDED | DT_RPATH | DT_RUNPATH | DT_DEPAUDIT | DT_AUDIT | DT_AUXILIARY | DT_FILTER
        ) {
            return Err(InitError::Bundle);
        }
    }
    if !terminated {
        return Err(InitError::Bundle);
    }
    Ok(())
}

fn verify_bundle_script(bytes: &[u8], logical_interpreter: &str) -> Result<(), InitError> {
    let first_line = bytes
        .split(|byte| *byte == b'\n')
        .next()
        .and_then(|line| line.strip_suffix(b"\r").or(Some(line)))
        .and_then(|line| std::str::from_utf8(line).ok())
        .ok_or(InitError::Bundle)?;
    if first_line != format!("#!{logical_interpreter}") {
        return Err(InitError::Bundle);
    }
    Ok(())
}

#[cfg(feature = "init-runtime")]
pub async fn run_bridge<R, W>(
    input: R,
    output: W,
    bundle_root: &Path,
    limits: ProtocolLimits,
) -> Result<(), InitError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    run_bridge_inner(input, output, bundle_root, limits, false).await
}

#[cfg(feature = "init-runtime")]
const IMAGE_MCP_BUNDLE_ROOT: &str = "/opt/zen-agent/mcp";

/// Session mode: the whole image is pinned and read-only. Keep bundle hashes,
/// while allowing preinstalled image interpreters and dynamic dependencies.
#[cfg(feature = "init-runtime")]
pub async fn run_image_bridge<R, W>(
    input: R,
    output: W,
    bundle_root: &Path,
    limits: ProtocolLimits,
) -> Result<(), InitError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let canonical_bundle =
        resolve_image_bundle_root(Path::new(IMAGE_MCP_BUNDLE_ROOT), bundle_root)?;
    run_bridge_inner(input, output, &canonical_bundle, limits, true).await
}

/// Test-only helper for exercising `OneShot` / `ProcessSession` bridge streaming
/// on Linux glibc hosts where `std::env::current_exe()` is dynamically linked.
/// Production `run_bridge` always enforces static Linux ABI checks.
#[cfg(feature = "test-support")]
pub async fn run_bridge_for_host_test<R, W>(
    input: R,
    output: W,
    bundle_root: &Path,
    limits: ProtocolLimits,
) -> Result<(), InitError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    run_bridge_inner(input, output, bundle_root, limits, true).await
}

#[cfg(feature = "init-runtime")]
fn resolve_image_bundle_root(
    allowed_root: &Path,
    bundle_root: &Path,
) -> Result<PathBuf, InitError> {
    if !bundle_root.is_absolute()
        || bundle_root
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
        || !bundle_root.starts_with(allowed_root)
    {
        return Err(InitError::Bundle);
    }
    let metadata = std::fs::symlink_metadata(bundle_root).map_err(|_| InitError::Bundle)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(InitError::Bundle);
    }
    let canonical_allowed = std::fs::canonicalize(allowed_root).map_err(|_| InitError::Bundle)?;
    let canonical_bundle = std::fs::canonicalize(bundle_root).map_err(|_| InitError::Bundle)?;
    if !canonical_bundle.is_dir() || !canonical_bundle.starts_with(&canonical_allowed) {
        return Err(InitError::Bundle);
    }
    Ok(canonical_bundle)
}

#[cfg(feature = "init-runtime")]
async fn run_bridge_inner<R, W>(
    mut input: R,
    mut output: W,
    bundle_root: &Path,
    limits: ProtocolLimits,
    image_bundle: bool,
) -> Result<(), InitError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let activation = read_frame(&mut input, limits)
        .await
        .map_err(|_| InitError::Protocol)?;
    let Frame::Activate {
        mode,
        argv,
        working_directory,
        environment,
        max_output_bytes,
        ttl_ms,
        stdin,
        ..
    } = activation
    else {
        return Err(InitError::Protocol);
    };
    let manifest = if image_bundle {
        WorkloadBundleManifest::load_and_verify(bundle_root)?
    } else {
        load_runtime_bundle(bundle_root)?
    };
    let mut command = manifest.command(bundle_root, &argv)?;
    configure_child_process_tree(&mut command)?;
    command
        .env_clear()
        .envs(environment)
        .current_dir(&working_directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|_| InitError::Spawn)?;
    let pid = child.id().ok_or(InitError::Spawn)?;
    write_frame(
        &mut output,
        &Frame::Ready {
            pid,
            executable_identity: manifest.entry_sha256.clone(),
        },
        limits,
    )
    .await
    .map_err(|_| InitError::Io)?;

    let mut child_stdin = child.stdin.take().ok_or(InitError::Spawn)?;
    match mode {
        ActivationMode::OneShot => {
            let mut child_stdout = child.stdout.take().ok_or(InitError::Spawn)?;
            let mut child_stderr = child.stderr.take().ok_or(InitError::Spawn)?;
            let mut stdin_writer = tokio::spawn(async move {
                child_stdin
                    .write_all(&stdin)
                    .await
                    .map_err(|_| InitError::Io)?;
                child_stdin.shutdown().await.map_err(|_| InitError::Io)
            });
            let frame_bytes = limits.max_frame_bytes().clamp(1, 64 * 1024);
            let output_limit =
                usize::try_from(max_output_bytes).map_err(|_| InitError::OutputLimit)?;
            let mut stdout_buffer = vec![0_u8; frame_bytes];
            let mut stderr_buffer = vec![0_u8; frame_bytes];
            let mut stdout_open = true;
            let mut stderr_open = true;
            let mut stdin_done = false;
            let mut status = None;
            let mut total = 0usize;
            let stream_result = loop {
                if stdin_done && !stdout_open && !stderr_open {
                    if let Some(status) = status {
                        break Ok(status);
                    }
                }
                tokio::select! {
                    result = child_stdout.read(&mut stdout_buffer), if stdout_open => {
                        match result {
                            Ok(0) => stdout_open = false,
                            Ok(count) => {
                                let Some(next_total) = total.checked_add(count) else {
                                    break Err(InitError::OutputLimit);
                                };
                                total = next_total;
                                if total > output_limit {
                                    break Err(InitError::OutputLimit);
                                }
                                if write_frame(
                                    &mut output,
                                    &Frame::Stdout {
                                        exchange_id: None,
                                        payload: stdout_buffer[..count].to_vec(),
                                    },
                                    limits,
                                )
                                .await
                                .is_err()
                                {
                                    break Err(InitError::Io);
                                }
                            }
                            Err(_) => break Err(InitError::Io),
                        }
                    }
                    result = child_stderr.read(&mut stderr_buffer), if stderr_open => {
                        match result {
                            Ok(0) => stderr_open = false,
                            Ok(count) => {
                                let Some(next_total) = total.checked_add(count) else {
                                    break Err(InitError::OutputLimit);
                                };
                                total = next_total;
                                if total > output_limit {
                                    break Err(InitError::OutputLimit);
                                }
                                if write_frame(
                                    &mut output,
                                    &Frame::Stderr {
                                        exchange_id: None,
                                        payload: stderr_buffer[..count].to_vec(),
                                    },
                                    limits,
                                )
                                .await
                                .is_err()
                                {
                                    break Err(InitError::Io);
                                }
                            }
                            Err(_) => break Err(InitError::Io),
                        }
                    }
                    result = child.wait(), if status.is_none() => {
                        match result {
                            Ok(value) => {
                                if quiesce_workload_tree(
                                    pid,
                                    Instant::now() + WORKLOAD_QUIESCE_TIMEOUT,
                                )
                                .await
                                .is_err()
                                {
                                    break Err(InitError::Io);
                                }
                                status = Some(value);
                            }
                            Err(_) => break Err(InitError::Io),
                        }
                    }
                    result = &mut stdin_writer, if !stdin_done => {
                        match result {
                            Ok(Ok(())) => stdin_done = true,
                            _ => break Err(InitError::Io),
                        }
                    }
                }
            };
            let status = match stream_result {
                Ok(status) => status,
                Err(error) => {
                    stdin_writer.abort();
                    terminate_process_tree(&mut child, pid).await?;
                    let _ = child.wait().await;
                    quiesce_workload_tree(pid, Instant::now() + WORKLOAD_QUIESCE_TIMEOUT).await?;
                    return Err(error);
                }
            };
            // The workload tree is quiescent before Exit; the host may now
            // export output while this bridge remains in its terminal barrier.
            write_frame(
                &mut output,
                &Frame::Exit {
                    code: status.code().unwrap_or(255),
                },
                limits,
            )
            .await
            .map_err(|_| InitError::Io)?;
            match tokio::time::timeout(
                OUTPUT_EXPORT_BARRIER_TIMEOUT,
                read_frame(&mut input, limits),
            )
            .await
            {
                Ok(Ok(Frame::Terminate)) | Ok(Err(_)) => {}
                Ok(Ok(_)) => return Err(InitError::Protocol),
                Err(_) => return Err(InitError::Io),
            }
        }
        ActivationMode::ProcessSession => {
            child_stdin
                .write_all(&stdin)
                .await
                .map_err(|_| InitError::Io)?;
            // Session framing/correlation is adapter-owned. The init writes each
            // exchange (including zero length) to the same child and emits an
            // explicit end marker; stream EOF is never synthesized as input.
            let mut child_stdout = child.stdout.take().ok_or(InitError::Spawn)?;
            let mut child_stderr = child.stderr.take().ok_or(InitError::Spawn)?;
            let deadline =
                Instant::now() + Duration::from_millis(ttl_ms.ok_or(InitError::Protocol)?);
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let next = tokio::time::timeout(remaining, read_frame(&mut input, limits)).await;
                match next {
                    Ok(Ok(Frame::Exchange {
                        exchange_id,
                        timeout_ms,
                        payload,
                    })) => {
                        let exchange_deadline = Instant::now()
                            + Duration::from_millis(timeout_ms)
                                .min(deadline.saturating_duration_since(Instant::now()));
                        let delivery = tokio::time::timeout(
                            exchange_deadline.saturating_duration_since(Instant::now()),
                            async {
                                child_stdin.write_all(&payload).await?;
                                child_stdin.flush().await
                            },
                        )
                        .await;
                        if !matches!(delivery, Ok(Ok(()))) {
                            terminate_process_tree(&mut child, pid).await?;
                            let _ = child.wait().await;
                            quiesce_workload_tree(pid, Instant::now() + WORKLOAD_QUIESCE_TIMEOUT)
                                .await?;
                            return Err(InitError::Io);
                        }
                        let frame_chunk_cap = limits.max_frame_bytes().clamp(1, 64 * 1024);
                        let mut stdout = vec![0_u8; frame_chunk_cap];
                        let mut stderr = vec![0_u8; frame_chunk_cap];
                        let mut total = 0_u64;
                        let mut truncated = false;
                        loop {
                            let remaining =
                                exchange_deadline.saturating_duration_since(Instant::now());
                            if remaining.is_zero() || total >= max_output_bytes {
                                truncated = total >= max_output_bytes;
                                break;
                            }
                            let max_chunk = usize::try_from(max_output_bytes - total)
                                .unwrap_or(usize::MAX)
                                .min(frame_chunk_cap);
                            let read = tokio::time::timeout(remaining, async {
                                tokio::select! {
                                    result = child_stdout.read(&mut stdout[..max_chunk]) => result.map(|count| (true, count)),
                                    result = child_stderr.read(&mut stderr[..max_chunk]) => result.map(|count| (false, count)),
                                }
                            }).await;
                            let Ok(Ok((is_stdout, count))) = read else {
                                break;
                            };
                            if count == 0 {
                                break;
                            }
                            let Some(next_total) = total.checked_add(count as u64) else {
                                let _ = cleanup_process_session(&mut child, pid).await;
                                return Err(InitError::OutputLimit);
                            };
                            total = next_total;
                            let frame = if is_stdout {
                                Frame::Stdout {
                                    exchange_id: Some(exchange_id),
                                    payload: stdout[..count].to_vec(),
                                }
                            } else {
                                Frame::Stderr {
                                    exchange_id: Some(exchange_id),
                                    payload: stderr[..count].to_vec(),
                                }
                            };
                            if write_frame(&mut output, &frame, limits).await.is_err() {
                                let _ = cleanup_process_session(&mut child, pid).await;
                                return Err(InitError::Io);
                            }
                            // Return complete line data promptly. The caller retains
                            // partial messages and correlates protocol responses.
                            if is_stdout && stdout[..count].contains(&b'\n') {
                                break;
                            }
                        }
                        if write_frame(
                            &mut output,
                            &Frame::ReplyEnd {
                                exchange_id,
                                truncated,
                            },
                            limits,
                        )
                        .await
                        .is_err()
                        {
                            let _ = cleanup_process_session(&mut child, pid).await;
                            return Err(InitError::Io);
                        }
                    }
                    Ok(Ok(Frame::Terminate)) => {
                        terminate_process_tree(&mut child, pid).await?;
                        let status = child.wait().await.ok();
                        quiesce_workload_tree(pid, Instant::now() + WORKLOAD_QUIESCE_TIMEOUT)
                            .await?;
                        let _ = write_frame(
                            &mut output,
                            &Frame::Exit {
                                code: status.and_then(|s| s.code()).unwrap_or(0),
                            },
                            limits,
                        )
                        .await;
                        return Ok(());
                    }
                    Ok(Err(_)) | Err(_) => {
                        cleanup_process_session(&mut child, pid).await?;
                        return Ok(());
                    }
                    Ok(Ok(_)) => {
                        let _ = cleanup_process_session(&mut child, pid).await;
                        return Err(InitError::Protocol);
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(all(target_os = "linux", feature = "init-runtime"))]
fn load_runtime_bundle(bundle_root: &Path) -> Result<WorkloadBundleManifest, InitError> {
    let image_platform = match std::env::consts::ARCH {
        "x86_64" => "linux/amd64",
        "aarch64" => "linux/arm64",
        _ => return Err(InitError::Bundle),
    };
    WorkloadBundleManifest::load_and_verify_linux_abi(bundle_root, image_platform)
}

#[cfg(all(not(target_os = "linux"), feature = "init-runtime"))]
fn load_runtime_bundle(bundle_root: &Path) -> Result<WorkloadBundleManifest, InitError> {
    WorkloadBundleManifest::load_and_verify(bundle_root)
}

#[cfg(all(unix, feature = "init-runtime"))]
fn configure_child_process_tree(command: &mut Command) -> Result<(), InitError> {
    #[cfg(target_os = "linux")]
    {
        // The init is PID 1 in the OCI container; subreaper is also enabled so the
        // same behavior remains testable when launched directly.
        let result = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) };
        if result != 0 {
            return Err(InitError::Spawn);
        }
    }
    command.process_group(0);
    Ok(())
}

#[cfg(all(not(unix), feature = "init-runtime"))]
fn configure_child_process_tree(_command: &mut Command) -> Result<(), InitError> {
    Ok(())
}

#[cfg(feature = "init-runtime")]
async fn cleanup_process_session(
    child: &mut tokio::process::Child,
    pid: u32,
) -> Result<(), InitError> {
    terminate_process_tree(child, pid).await?;
    let _ = child.wait().await;
    quiesce_workload_tree(pid, Instant::now() + WORKLOAD_QUIESCE_TIMEOUT).await
}

#[cfg(all(unix, feature = "init-runtime"))]
async fn terminate_process_tree(
    child: &mut tokio::process::Child,
    pid: u32,
) -> Result<(), InitError> {
    if let Some(pgid) = i32::try_from(pid).ok().filter(|&p| p > 1) {
        if unsafe { libc::kill(-pgid, libc::SIGKILL) } == 0 {
            return Ok(());
        }
    }
    child.kill().await.map_err(|_| InitError::Io)
}

#[cfg(all(not(unix), feature = "init-runtime"))]
async fn terminate_process_tree(
    child: &mut tokio::process::Child,
    _pid: u32,
) -> Result<(), InitError> {
    child.kill().await.map_err(|_| InitError::Io)
}

#[cfg(all(unix, feature = "init-runtime"))]
pub async fn quiesce_workload_tree(primary_pgid: u32, deadline: Instant) -> Result<(), InitError> {
    let pgid = i32::try_from(primary_pgid).map_err(|_| InitError::Io)?;
    if pgid <= 1 {
        return Err(InitError::Io);
    }
    signal_workload_group(pgid, libc::SIGTERM)?;
    let escalation = Instant::now() + WORKLOAD_TERM_GRACE;
    let mut escalated = false;
    loop {
        let mut status = 0;
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        if pid > 0 {
            continue;
        }
        if pid < 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ECHILD) {
                return Ok(());
            }
            if error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(InitError::Io);
        }
        if Instant::now() >= escalation && !escalated {
            signal_workload_group(pgid, libc::SIGKILL)?;
            escalated = true;
        }
        if Instant::now() >= deadline {
            signal_workload_group(pgid, libc::SIGKILL)?;
            return Err(InitError::Io);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(all(unix, feature = "init-runtime"))]
fn signal_workload_group(pgid: i32, signal: i32) -> Result<(), InitError> {
    if unsafe { libc::kill(-pgid, signal) } == 0 {
        return Ok(());
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
        return Ok(());
    }
    Err(InitError::Io)
}

#[cfg(all(not(unix), feature = "init-runtime"))]
pub async fn quiesce_workload_tree(
    _primary_pgid: u32,
    _deadline: Instant,
) -> Result<(), InitError> {
    Ok(())
}

#[cfg(all(test, target_os = "linux", feature = "init-runtime"))]
mod quiescence_tests {
    use super::*;

    const FIXTURE_MODE: &str = "ZEN_INIT_QUIESCE_FIXTURE_MODE";
    const FIXTURE_ROOT: &str = "ZEN_INIT_QUIESCE_FIXTURE_ROOT";

    fn test_lock() -> &'static tokio::sync::Mutex<()> {
        static TEST_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
        TEST_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
    }

    #[test]
    fn descendant_fixture() {
        let Ok(mode) = std::env::var(FIXTURE_MODE) else {
            return;
        };
        let root = PathBuf::from(std::env::var_os(FIXTURE_ROOT).expect("fixture root"));
        if mode.starts_with("parent") {
            let descendant_mode = if mode == "parent-escaped" {
                "escaped-descendant"
            } else {
                "descendant"
            };
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "init_runtime::quiescence_tests::descendant_fixture",
                ])
                .env(FIXTURE_MODE, descendant_mode)
                .env(FIXTURE_ROOT, &root)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            std::fs::write(root.join("descendant.pid"), child.id().to_string()).unwrap();
            for _ in 0..100 {
                if root.join("descendant.ready").exists() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("descendant did not become ready");
        } else {
            unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
            if mode == "escaped-descendant" {
                assert!(unsafe { libc::setsid() } > 0);
            }
            std::fs::write(root.join("descendant.ready"), b"ready").unwrap();
            std::thread::sleep(Duration::from_millis(700));
            std::fs::write(root.join("late-output"), b"sentinel").unwrap();
        }
    }

    async fn spawn_descendant(root: &Path, escaped: bool) -> (u32, i32) {
        assert_eq!(
            unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) },
            0
        );
        let mut parent = Command::new(std::env::current_exe().unwrap());
        parent
            .args([
                "--exact",
                "init_runtime::quiescence_tests::descendant_fixture",
            ])
            .env(
                FIXTURE_MODE,
                if escaped { "parent-escaped" } else { "parent" },
            )
            .env(FIXTURE_ROOT, root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let mut parent = parent.spawn().unwrap();
        let pgid = parent.id().unwrap();
        assert!(parent.wait().await.unwrap().success());
        let descendant = std::fs::read_to_string(root.join("descendant.pid"))
            .unwrap()
            .parse()
            .unwrap();
        (pgid, descendant)
    }

    #[tokio::test]
    async fn one_shot_quiescence_reaps_termination_ignoring_descendant_before_export() {
        let _serial = test_lock().lock().await;
        let root = tempfile::tempdir().unwrap();
        let (pgid, descendant) = spawn_descendant(root.path(), false).await;
        quiesce_workload_tree(pgid, Instant::now() + Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(unsafe { libc::kill(descendant, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
        tokio::time::sleep(Duration::from_millis(750)).await;
        assert!(!root.path().join("late-output").exists());
    }

    #[tokio::test]
    async fn quiescence_deadline_fails_when_an_adopted_child_escapes_the_process_group() {
        let _serial = test_lock().lock().await;
        let root = tempfile::tempdir().unwrap();
        let (pgid, descendant) = spawn_descendant(root.path(), true).await;
        assert!(matches!(
            quiesce_workload_tree(pgid, Instant::now() + Duration::from_millis(20)).await,
            Err(InitError::Io)
        ));
        unsafe {
            libc::kill(descendant, libc::SIGKILL);
            libc::waitpid(descendant, std::ptr::null_mut(), 0);
        }
        assert!(!root.path().join("late-output").exists());
    }
}

fn verify_file(root: &Path, relative: &str, expected: &str) -> Result<(), InitError> {
    let path = checked_bundle_path(root, relative)?;
    let metadata = std::fs::symlink_metadata(&path).map_err(|_| InitError::Bundle)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(InitError::Bundle);
    }
    let bytes = std::fs::read(path).map_err(|_| InitError::Bundle)?;
    let actual = format!("sha256:{:x}", Sha256::digest(bytes));
    if actual != expected {
        return Err(InitError::Bundle);
    }
    Ok(())
}

fn checked_bundle_path(root: &Path, relative: &str) -> Result<PathBuf, InitError> {
    let relative = Path::new(relative);
    if relative.is_absolute()
        || relative.as_os_str().is_empty()
        || relative.to_string_lossy().contains([':', '\\'])
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(InitError::Bundle);
    }
    let root = std::fs::canonicalize(root).map_err(|_| InitError::Bundle)?;
    let candidate = root.join(relative);
    let canonical = std::fs::canonicalize(candidate).map_err(|_| InitError::Bundle)?;
    if !canonical.starts_with(&root) {
        return Err(InitError::Bundle);
    }
    Ok(canonical)
}

#[cfg(all(test, feature = "init-runtime"))]
mod image_bundle_root_tests {
    use super::*;

    #[test]
    fn image_bundle_root_accepts_canonical_child_and_rejects_traversal_and_symlinks() {
        let base = tempfile::tempdir().unwrap();
        let allowed = base.path().join("mcp");
        let valid_child = allowed.join("server-a");
        let outside = base.path().join("workspace-evil");
        std::fs::create_dir_all(&valid_child).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let resolved = resolve_image_bundle_root(&allowed, &valid_child).unwrap();
        assert_eq!(resolved, std::fs::canonicalize(&valid_child).unwrap());

        // Reject lexical `..` traversal out of allowed root.
        let traversal = allowed.join("..").join("workspace-evil");
        assert!(matches!(
            resolve_image_bundle_root(&allowed, &traversal),
            Err(InitError::Bundle)
        ));

        // Reject `..` even if it stays inside allowed root.
        let dotdot_inside = valid_child.join("..").join("server-a");
        assert!(matches!(
            resolve_image_bundle_root(&allowed, &dotdot_inside),
            Err(InitError::Bundle)
        ));

        // Reject completely outside paths and relative paths.
        assert!(matches!(
            resolve_image_bundle_root(&allowed, &outside),
            Err(InitError::Bundle)
        ));
        assert!(matches!(
            resolve_image_bundle_root(&allowed, Path::new("mcp/server-a")),
            Err(InitError::Bundle)
        ));

        #[cfg(unix)]
        {
            let link_escape = allowed.join("link-evil");
            std::os::unix::fs::symlink(&outside, &link_escape).unwrap();
            assert!(matches!(
                resolve_image_bundle_root(&allowed, &link_escape),
                Err(InitError::Bundle)
            ));

            let nested_escape_parent = allowed.join("link-parent");
            std::os::unix::fs::symlink(&outside, &nested_escape_parent).unwrap();
            std::fs::create_dir_all(outside.join("nested")).unwrap();
            assert!(matches!(
                resolve_image_bundle_root(&allowed, &nested_escape_parent.join("nested")),
                Err(InitError::Bundle)
            ));
        }
    }
}
