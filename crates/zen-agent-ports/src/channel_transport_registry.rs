use crate::channel_adapter::{ChannelAdapterPort, ChannelTransportPort};
use crate::feishu_delivery::FeishuOutboundTransportPort;
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const CHANNEL_TRANSPORT_REGISTRY_REDACTION_MARKER: &str =
    "redacted:channel-transport-registry:v1";

#[derive(Clone)]
pub enum ChannelInboundHandle {
    ChannelTransport(Arc<dyn ChannelTransportPort>),
}

#[derive(Clone)]
pub enum ChannelOutboundHandle {
    ChannelTransport(Arc<dyn ChannelTransportPort>),
    Feishu(Arc<dyn FeishuOutboundTransportPort>),
}

#[derive(Clone)]
pub enum ChannelCheckHandle {
    ChannelTransport(Arc<dyn ChannelTransportPort>),
    Feishu(Arc<dyn FeishuOutboundTransportPort>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelTransportRegistryDiagnostic {
    pub adapter_id: String,
    pub adapter_kind: String,
    pub adapter_resolved: bool,
    pub inbound_supported: bool,
    pub outbound_supported: bool,
    pub check_supported: bool,
    pub reason_code: String,
    pub redaction_marker: String,
}

#[async_trait]
pub trait ChannelTransportRegistryPort: Send + Sync {
    async fn resolve_adapter(&self, adapter_id: &str) -> Result<Arc<dyn ChannelAdapterPort>>;

    async fn resolve_inbound_transport(
        &self,
        adapter_id: &str,
    ) -> Result<Option<ChannelInboundHandle>>;

    async fn resolve_outbound_transport(
        &self,
        adapter_id: &str,
    ) -> Result<Option<ChannelOutboundHandle>>;

    async fn resolve_check_transport(&self, adapter_id: &str)
        -> Result<Option<ChannelCheckHandle>>;

    async fn diagnose_adapter(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportRegistryDiagnostic>;
}
