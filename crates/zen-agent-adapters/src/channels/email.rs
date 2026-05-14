use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::json;
use time::OffsetDateTime;
use zen_agent_domain::EgressEvent;
use zen_agent_ports::{
    ChannelAdapterPort, ChannelAdapterTestResult, ChannelTransportPort, NormalizedChannelInbound,
    OutboundChannelMessage, TransportPollBatch, TransportSendOutcome, TransportTestResult,
};

#[derive(Debug, Clone)]
pub struct EmailChannelAdapter {
    adapter_id: String,
}

impl EmailChannelAdapter {
    pub fn new(adapter_id: impl Into<String>) -> Self {
        Self {
            adapter_id: adapter_id.into(),
        }
    }
}

#[async_trait]
impl ChannelAdapterPort for EmailChannelAdapter {
    async fn normalize_inbound(
        &self,
        raw_payload_json: String,
    ) -> Result<NormalizedChannelInbound> {
        let payload: serde_json::Value = serde_json::from_str(&raw_payload_json)?;
        Ok(NormalizedChannelInbound {
            external_message_id: required_string(&payload, "message_id")?,
            external_thread_id: required_string(&payload, "thread_id")?,
            external_user_id: required_string(&payload, "from")?,
            text: required_string(&payload, "text")?,
            attachments_json: "[]".to_owned(),
        })
    }

    async fn render_outbound(&self, event: &EgressEvent) -> Result<OutboundChannelMessage> {
        if event.body_text.contains("simulate:render-failure") {
            return Err(anyhow!("render failed: simulated adapter failure"));
        }
        Ok(OutboundChannelMessage {
            external_thread_id: event.thread_binding_id.0.to_string(),
            body_text: event.body_text.clone(),
            payload_json: json!({
                "adapter_id": self.adapter_id,
                "content_type": "text/plain",
                "text": event.body_text,
            })
            .to_string(),
        })
    }

    async fn test_channel(&self) -> Result<ChannelAdapterTestResult> {
        Ok(ChannelAdapterTestResult {
            adapter_id: self.adapter_id.clone(),
            status: "CONTRACT_READY".to_owned(),
            details: "no-network Email adapter contract ready".to_owned(),
        })
    }
}

#[async_trait]
impl ChannelTransportPort for EmailChannelAdapter {
    async fn test_transport(&self) -> Result<TransportTestResult> {
        Ok(TransportTestResult {
            adapter_id: self.adapter_id.clone(),
            status: "PILOT_READY".to_owned(),
            details: "fixture-backed Email transport pilot; no external network".to_owned(),
            checked_at: OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
        })
    }

    async fn poll_inbound(&self, cursor: Option<String>) -> Result<TransportPollBatch> {
        if cursor.as_deref() == Some("fixture-mail-2") {
            return Ok(TransportPollBatch {
                adapter_id: self.adapter_id.clone(),
                cursor,
                next_cursor: Some("fixture-mail-2".to_owned()),
                messages: vec![],
                degraded_reason: None,
            });
        }

        Ok(TransportPollBatch {
            adapter_id: self.adapter_id.clone(),
            cursor,
            next_cursor: Some("fixture-mail-2".to_owned()),
            messages: vec![NormalizedChannelInbound {
                external_message_id: "fixture-mail-1".to_owned(),
                external_thread_id: "subject:v0.5.2-pilot".to_owned(),
                external_user_id: "pilot@example.com".to_owned(),
                text: "hello from fixture email transport".to_owned(),
                attachments_json: "[]".to_owned(),
            }],
            degraded_reason: None,
        })
    }

    async fn send_outbound(
        &self,
        message: OutboundChannelMessage,
    ) -> Result<TransportSendOutcome> {
        if message
            .body_text
            .contains("simulate:transport-send-failure")
        {
            return Err(anyhow!(
                "transport send failed: simulated fixture failure"
            ));
        }

        Ok(TransportSendOutcome {
            adapter_id: self.adapter_id.clone(),
            external_thread_id: message.external_thread_id,
            status: "SENT".to_owned(),
            provider_message_id: Some(format!("fixture-send-{}", self.adapter_id)),
            details: "fixture-backed Email send accepted without external network".to_owned(),
        })
    }
}

fn required_string(payload: &serde_json::Value, key: &str) -> Result<String> {
    payload
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow!("Email payload missing {key}"))
}
