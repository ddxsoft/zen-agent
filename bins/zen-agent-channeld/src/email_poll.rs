use crate::client::ChanneldServiceClient;
use crate::config::EmailPollConfig;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use serde::Serialize;
use std::fs;
use zen_agent_ports::{
    ChannelInboundHandle, ChannelTransportRegistryPort, NormalizedChannelInbound,
};
use zen_agent_proto::control::{SubmitChannelIngressReply, SubmitChannelIngressRequest};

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
pub trait ChannelIngressSubmitter {
    async fn submit_channel_ingress(
        &mut self,
        request: SubmitChannelIngressRequest,
    ) -> Result<SubmitChannelIngressReply>;
}

#[async_trait]
impl ChannelIngressSubmitter for ChanneldServiceClient {
    async fn submit_channel_ingress(
        &mut self,
        request: SubmitChannelIngressRequest,
    ) -> Result<SubmitChannelIngressReply> {
        ChanneldServiceClient::submit_channel_ingress(self, request).await
    }
}

pub fn build_submit_channel_ingress_request(
    adapter_id: &str,
    message: &NormalizedChannelInbound,
) -> SubmitChannelIngressRequest {
    SubmitChannelIngressRequest {
        adapter_id: adapter_id.to_owned(),
        external_message_id: message.external_message_id.clone(),
        external_thread_id: message.external_thread_id.clone(),
        external_user_id: message.external_user_id.clone(),
        text: message.text.clone(),
        attachments_json: message.attachments_json.clone(),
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
    S: ChannelIngressSubmitter + Send,
{
    let previous_cursor = checkpoint.cursor.clone();
    let inbound = registry
        .resolve_inbound_transport(&config.adapter_id)
        .await?
        .ok_or_else(|| anyhow!("channel.registry.inbound_unsupported"))?;
    let ChannelInboundHandle::ChannelTransport(transport) = inbound;
    let batch = transport.poll_inbound(previous_cursor.clone()).await?;
    let messages: Vec<_> = batch
        .messages
        .into_iter()
        .take(config.batch_limit)
        .collect();

    let mut accepted = 0usize;
    for message in &messages {
        let request = build_submit_channel_ingress_request(&config.adapter_id, message);
        submitter.submit_channel_ingress(request).await?;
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
    let trimmed = payload.trim();
    Ok(EmailPollCheckpoint {
        cursor: (!trimmed.is_empty()).then(|| trimmed.to_owned()),
    })
}

pub fn persist_checkpoint(path: Option<&str>, checkpoint: &EmailPollCheckpoint) -> Result<()> {
    let Some(path) = path else {
        return Ok(());
    };
    fs::write(path, checkpoint.cursor.clone().unwrap_or_default())
        .with_context(|| format!("failed to write email checkpoint file: {path}"))?;
    Ok(())
}

pub async fn run_email_poll_loop<R, S, Shutdown>(
    config: EmailPollConfig,
    registry: R,
    mut submitter: S,
    shutdown: Shutdown,
) -> Result<EmailPollBatchOutcome>
where
    R: ChannelTransportRegistryPort + Send + Sync,
    S: ChannelIngressSubmitter + Send,
    Shutdown: std::future::Future<Output = ()> + Send,
{
    let mut checkpoint = load_checkpoint(config.checkpoint_path.as_deref())?;
    tokio::pin!(shutdown);
    tokio::select! {
        result = poll_email_once(&config, &registry, &mut checkpoint, &mut submitter) => {
            match result {
                Ok(outcome) => {
                    persist_checkpoint(config.checkpoint_path.as_deref(), &checkpoint)?;
                    Ok(outcome)
                }
                Err(_) => Ok(EmailPollBatchOutcome {
                    adapter_id: config.adapter_id,
                    previous_cursor: checkpoint.cursor.clone(),
                    next_cursor: checkpoint.cursor,
                    polled_messages: 0,
                    accepted_messages: 0,
                    checkpoint_advanced: false,
                    retryable: true,
                    reason_code: "channeld.email_poll.retryable_failure".to_owned(),
                    redaction_marker: CHANNELD_EMAIL_POLL_REDACTION_MARKER.to_owned(),
                }),
            }
        }
        _ = &mut shutdown => Ok(EmailPollBatchOutcome {
            adapter_id: config.adapter_id,
            previous_cursor: checkpoint.cursor.clone(),
            next_cursor: checkpoint.cursor,
            polled_messages: 0,
            accepted_messages: 0,
            checkpoint_advanced: false,
            retryable: false,
            reason_code: "channeld.email_poll.shutdown".to_owned(),
            redaction_marker: CHANNELD_EMAIL_POLL_REDACTION_MARKER.to_owned(),
        })
    }
}
