use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_adapters::{
    BoundedFeishuHttpClient, EmailChannelAdapter, EnvFeishuOutboundSecretResolver,
    FeishuChannelAdapter, FeishuOutboundTransport,
};
use zen_agent_ports::{
    ChannelAdapterPort, ChannelCheckHandle, ChannelInboundHandle, ChannelOutboundHandle,
    ChannelStreamCapability, ChannelStreamDeliveryPort, ChannelStreamHandle, ChannelTransportPort,
    ChannelTransportRegistryDiagnostic, ChannelTransportRegistryPort, FeishuOutboundTransportPort,
    CHANNEL_TRANSPORT_REGISTRY_REDACTION_MARKER,
};

#[derive(Clone, Default)]
pub struct ChannelTransportRegistry {
    feishu_outbound_override: Option<Arc<dyn FeishuOutboundTransportPort>>,
    feishu_stream_override: Option<Arc<dyn ChannelStreamDeliveryPort>>,
}

impl ChannelTransportRegistry {
    pub fn with_feishu_outbound_for_test(
        mut self,
        transport: Arc<dyn FeishuOutboundTransportPort>,
    ) -> Self {
        self.feishu_outbound_override = Some(transport);
        self
    }

    pub fn with_feishu_stream_for_test(
        mut self,
        transport: Arc<dyn ChannelStreamDeliveryPort>,
    ) -> Self {
        self.feishu_stream_override = Some(transport);
        self
    }

    fn adapter_kind(adapter_id: &str) -> Result<RegistryAdapterKind> {
        if adapter_id.starts_with("email.") {
            Ok(RegistryAdapterKind::Email)
        } else if adapter_id.starts_with("feishu.") {
            Ok(RegistryAdapterKind::Feishu)
        } else {
            Err(anyhow!(
                "channel.registry.adapter_unsupported: unsupported adapter_id {adapter_id}"
            ))
        }
    }

    fn email_transport(adapter_id: &str) -> Arc<dyn ChannelTransportPort> {
        Arc::new(EmailChannelAdapter::new(adapter_id))
    }

    fn feishu_outbound(&self) -> Result<Arc<dyn FeishuOutboundTransportPort>> {
        if let Some(transport) = self.feishu_outbound_override.as_ref() {
            return Ok(transport.clone());
        }
        Ok(Arc::new(FeishuOutboundTransport::new(
            EnvFeishuOutboundSecretResolver,
            BoundedFeishuHttpClient::new()?,
        )))
    }

    fn feishu_stream(&self) -> Result<Arc<dyn ChannelStreamDeliveryPort>> {
        if let Some(transport) = self.feishu_stream_override.as_ref() {
            return Ok(transport.clone());
        }
        Ok(Arc::new(FeishuOutboundTransport::new(
            EnvFeishuOutboundSecretResolver,
            BoundedFeishuHttpClient::new()?,
        )))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegistryAdapterKind {
    Email,
    Feishu,
}

impl RegistryAdapterKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Email => "EMAIL",
            Self::Feishu => "FEISHU",
        }
    }
}

#[async_trait]
impl ChannelTransportRegistryPort for ChannelTransportRegistry {
    async fn resolve_adapter(&self, adapter_id: &str) -> Result<Arc<dyn ChannelAdapterPort>> {
        match Self::adapter_kind(adapter_id)? {
            RegistryAdapterKind::Email => Ok(Arc::new(EmailChannelAdapter::new(adapter_id))),
            RegistryAdapterKind::Feishu => Ok(Arc::new(FeishuChannelAdapter::new(adapter_id))),
        }
    }

    async fn resolve_inbound_transport(
        &self,
        adapter_id: &str,
    ) -> Result<Option<ChannelInboundHandle>> {
        match Self::adapter_kind(adapter_id)? {
            RegistryAdapterKind::Email => Ok(Some(ChannelInboundHandle::ChannelTransport(
                Self::email_transport(adapter_id),
            ))),
            RegistryAdapterKind::Feishu => Ok(None),
        }
    }

    async fn resolve_outbound_transport(
        &self,
        adapter_id: &str,
    ) -> Result<Option<ChannelOutboundHandle>> {
        match Self::adapter_kind(adapter_id)? {
            RegistryAdapterKind::Email => Ok(Some(ChannelOutboundHandle::ChannelTransport(
                Self::email_transport(adapter_id),
            ))),
            RegistryAdapterKind::Feishu => {
                Ok(Some(ChannelOutboundHandle::Feishu(self.feishu_outbound()?)))
            }
        }
    }

    async fn resolve_check_transport(
        &self,
        adapter_id: &str,
    ) -> Result<Option<ChannelCheckHandle>> {
        match Self::adapter_kind(adapter_id)? {
            RegistryAdapterKind::Email => Ok(Some(ChannelCheckHandle::ChannelTransport(
                Self::email_transport(adapter_id),
            ))),
            RegistryAdapterKind::Feishu => {
                Ok(Some(ChannelCheckHandle::Feishu(self.feishu_outbound()?)))
            }
        }
    }

    async fn resolve_stream_transport(
        &self,
        adapter_id: &str,
    ) -> Result<Option<ChannelStreamHandle>> {
        match Self::adapter_kind(adapter_id)? {
            RegistryAdapterKind::Email => Ok(None),
            RegistryAdapterKind::Feishu => Ok(Some(ChannelStreamHandle::StreamDelivery(
                self.feishu_stream()?,
            ))),
        }
    }

    async fn stream_capability(&self, adapter_id: &str) -> Result<ChannelStreamCapability> {
        match Self::adapter_kind(adapter_id) {
            Ok(RegistryAdapterKind::Feishu) => {
                Ok(ChannelStreamCapability::supported(adapter_id, 1_500, 48))
            }
            Ok(RegistryAdapterKind::Email) => Ok(ChannelStreamCapability::unsupported(
                adapter_id,
                "channel.stream.unsupported_adapter",
            )),
            Err(_) => Ok(ChannelStreamCapability::unsupported(
                adapter_id,
                "channel.registry.adapter_unsupported",
            )),
        }
    }

    async fn diagnose_adapter(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportRegistryDiagnostic> {
        match Self::adapter_kind(adapter_id) {
            Ok(kind) => Ok(ChannelTransportRegistryDiagnostic {
                adapter_id: adapter_id.to_owned(),
                adapter_kind: kind.as_str().to_owned(),
                adapter_resolved: true,
                inbound_supported: kind == RegistryAdapterKind::Email,
                outbound_supported: true,
                check_supported: true,
                stream_supported: kind == RegistryAdapterKind::Feishu,
                stream_reason_code: if kind == RegistryAdapterKind::Feishu {
                    "channel.stream.supported".to_owned()
                } else {
                    "channel.stream.unsupported_adapter".to_owned()
                },
                reason_code: "channel.registry.ready".to_owned(),
                redaction_marker: CHANNEL_TRANSPORT_REGISTRY_REDACTION_MARKER.to_owned(),
            }),
            Err(_) => Ok(ChannelTransportRegistryDiagnostic {
                adapter_id: adapter_id.to_owned(),
                adapter_kind: "UNKNOWN".to_owned(),
                adapter_resolved: false,
                inbound_supported: false,
                outbound_supported: false,
                check_supported: false,
                stream_supported: false,
                stream_reason_code: "channel.registry.adapter_unsupported".to_owned(),
                reason_code: "channel.registry.adapter_unsupported".to_owned(),
                redaction_marker: CHANNEL_TRANSPORT_REGISTRY_REDACTION_MARKER.to_owned(),
            }),
        }
    }
}
