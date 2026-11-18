use crate::client::ChanneldServiceClient;
use crate::config::EmailPollConfig;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use serde::Serialize;
use std::fs;
use std::io::Write;
use std::path::Path;
use zen_agent_client::{IngressKind, UnifiedIngressRequest, UnifiedIngressSnapshot};
use zen_agent_ports::{
    ChannelInboundHandle, ChannelTransportRegistryPort, NormalizedChannelInbound,
};

pub const CHANNELD_EMAIL_POLL_REDACTION_MARKER: &str = "redacted:channeld-email-poll:v1";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EmailPollCheckpoint {
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmailPollBatchOutcome {
    pub adapter_id: String,
    pub previous_cursor: Option<String>,
    pub next_cursor: Option<String>,
    pub polled_messages: usize,
    pub accepted_messages: usize,
    pub checkpoint_advanced: bool,
    pub retryable: bool,
    pub reason_code: String,
    pub redaction_marker: String,
}

#[async_trait]
pub trait UnifiedIngressSubmitter {
    async fn submit_ingress(
        &mut self,
        request: UnifiedIngressRequest,
    ) -> Result<UnifiedIngressSnapshot>;
}

#[async_trait]
impl UnifiedIngressSubmitter for ChanneldServiceClient {
    async fn submit_ingress(
        &mut self,
        request: UnifiedIngressRequest,
    ) -> Result<UnifiedIngressSnapshot> {
        ChanneldServiceClient::submit_ingress(self, request).await
    }
}

pub fn build_submit_ingress_request(
    adapter_id: &str,
    message: &NormalizedChannelInbound,
) -> UnifiedIngressRequest {
    UnifiedIngressRequest {
        ingress_kind: IngressKind::Channel,
        adapter_id: adapter_id.to_owned(),
        external_message_id: Some(message.external_message_id.clone()),
        external_thread_id: message.external_thread_id.clone(),
        external_user_id: Some(message.external_user_id.clone()),
        text: message.text.clone(),
        attachments_json: Some(message.attachments_json.clone()),
        skill_names: Vec::new(),
    }
}

pub async fn poll_email_once<R, S>(
    config: &EmailPollConfig,
    registry: &R,
    checkpoint: &mut EmailPollCheckpoint,
    submitter: &mut S,
) -> Result<EmailPollBatchOutcome>
where
    R: ChannelTransportRegistryPort + ?Sized,
    S: UnifiedIngressSubmitter + Send,
{
    anyhow::ensure!(
        config.batch_limit > 0,
        "channeld.email_poll.invalid_batch_limit"
    );
    let previous_cursor = checkpoint.cursor.clone();
    let inbound = registry
        .resolve_inbound_transport(&config.adapter_id)
        .await?
        .ok_or_else(|| anyhow!("channel.registry.inbound_unsupported"))?;
    let ChannelInboundHandle::ChannelTransport(transport) = inbound;
    let batch = transport.poll_inbound(previous_cursor.clone()).await?;
    // The transport supplies only a batch-end cursor. A truncated prefix cannot
    // safely acknowledge it; the provider must paginate within this budget.
    anyhow::ensure!(
        batch.messages.len() <= config.batch_limit,
        "channeld.email_poll.batch_limit_exceeded"
    );
    let messages = batch.messages;

    let mut accepted = 0usize;
    for message in &messages {
        let request = build_submit_ingress_request(&config.adapter_id, message);
        submitter.submit_ingress(request).await?;
        accepted += 1;
    }

    checkpoint.cursor = batch.next_cursor.clone();
    Ok(EmailPollBatchOutcome {
        adapter_id: config.adapter_id.clone(),
        previous_cursor,
        next_cursor: checkpoint.cursor.clone(),
        polled_messages: messages.len(),
        accepted_messages: accepted,
        checkpoint_advanced: true,
        retryable: false,
        reason_code: "channeld.email_poll.batch_accepted".to_owned(),
        redaction_marker: CHANNELD_EMAIL_POLL_REDACTION_MARKER.to_owned(),
    })
}

pub fn load_checkpoint(path: Option<&str>) -> Result<EmailPollCheckpoint> {
    let Some(path) = path else {
        return Ok(EmailPollCheckpoint::default());
    };
    if !std::path::Path::new(path).exists() {
        return Ok(EmailPollCheckpoint::default());
    }
    let payload = fs::read_to_string(path)
        .with_context(|| format!("failed to read email checkpoint file: {path}"))?;
    Ok(EmailPollCheckpoint {
        cursor: (!payload.is_empty()).then_some(payload),
    })
}

pub fn persist_checkpoint(path: Option<&str>, checkpoint: &EmailPollCheckpoint) -> Result<()> {
    let Some(path) = path else {
        return Ok(());
    };
    let target = Path::new(path);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut pending = tempfile::NamedTempFile::new_in(parent)
        .context("failed to create email checkpoint temporary file")?;
    pending.write_all(checkpoint.cursor.as_deref().unwrap_or_default().as_bytes())?;
    pending.flush()?;
    pending.as_file().sync_all()?;
    replace_checkpoint(pending, target).context("failed to replace email checkpoint file")?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(not(windows))]
fn replace_checkpoint(pending: tempfile::NamedTempFile, target: &Path) -> std::io::Result<()> {
    pending.persist(target).map(|_| ()).map_err(|e| e.error)
}

#[cfg(windows)]
fn replace_checkpoint(pending: tempfile::NamedTempFile, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        ReplaceFileW, SetFileAttributesW, FILE_ATTRIBUTE_NORMAL,
    };
    fn wide(path: &Path) -> std::io::Result<Vec<u16>> {
        let mut value: Vec<_> = path.as_os_str().encode_wide().collect();
        if value.contains(&0) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "checkpoint path contains NUL",
            ));
        }
        value.push(0);
        Ok(value)
    }
    // Close the synced temporary file before replacement. TempPath removes it
    // on failure; readers of the old canonical file retain their original bytes.
    let pending = pending.into_temp_path();
    let source = wide(&pending)?;
    let destination = wide(target)?;
    // SAFETY: NUL-terminated path buffers remain alive for each synchronous call;
    // no optional backup or reserved pointers are supplied.
    unsafe {
        if SetFileAttributesW(source.as_ptr(), FILE_ATTRIBUTE_NORMAL) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        if ReplaceFileW(
            destination.as_ptr(),
            source.as_ptr(),
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        ) != 0
        {
            return Ok(());
        }
    }
    let error = std::io::Error::last_os_error();
    if error.kind() == std::io::ErrorKind::NotFound {
        // First commit has no destination to replace. The same-directory move
        // remains atomic; no delete-then-rename fallback is permitted.
        pending.persist(target).map_err(|e| e.error)
    } else {
        Err(error)
    }
}

pub async fn run_email_poll_loop<R, S, Shutdown>(
    config: EmailPollConfig,
    registry: R,
    mut submitter: S,
    shutdown: Shutdown,
) -> Result<EmailPollBatchOutcome>
where
    R: ChannelTransportRegistryPort + Send + Sync,
    S: UnifiedIngressSubmitter + Send,
    Shutdown: std::future::Future<Output = ()> + Send,
{
    if !config.enabled {
        shutdown.await;
        return Ok(terminal_outcome(
            &config.adapter_id,
            &EmailPollCheckpoint::default(),
            "channeld.email_poll.disabled",
        ));
    }
    anyhow::ensure!(
        config.interval_ms > 0,
        "channeld.email_poll.invalid_interval"
    );
    let mut checkpoint = load_checkpoint(config.checkpoint_path.as_deref())?;
    tokio::pin!(shutdown);
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(config.interval_ms));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! { biased;
            _ = &mut shutdown => break,
            _ = interval.tick() => {},
        }
        // A cancelled or failed batch cannot mutate the acknowledged cursor.
        let mut pending_checkpoint = checkpoint.clone();
        let result = tokio::select! { biased;
            _ = &mut shutdown => break,
            result = poll_email_once(&config, &registry, &mut pending_checkpoint, &mut submitter) => result,
        };
        match result {
            Ok(_) => {
                persist_checkpoint(config.checkpoint_path.as_deref(), &pending_checkpoint)?;
                checkpoint = pending_checkpoint;
            }
            Err(_) => {
                tracing::warn!(
                    reason_code = "channeld.email_poll.retryable_failure",
                    "email batch not acknowledged"
                );
            }
        }
    }
    Ok(terminal_outcome(
        &config.adapter_id,
        &checkpoint,
        "channeld.email_poll.shutdown",
    ))
}

fn terminal_outcome(
    adapter: &str,
    checkpoint: &EmailPollCheckpoint,
    reason: &str,
) -> EmailPollBatchOutcome {
    EmailPollBatchOutcome {
        adapter_id: adapter.into(),
        previous_cursor: checkpoint.cursor.clone(),
        next_cursor: checkpoint.cursor.clone(),
        polled_messages: 0,
        accepted_messages: 0,
        checkpoint_advanced: false,
        retryable: false,
        reason_code: reason.into(),
        redaction_marker: CHANNELD_EMAIL_POLL_REDACTION_MARKER.into(),
    }
}
